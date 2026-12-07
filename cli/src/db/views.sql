-- SPDX-License-Identifier: Apache-2.0
--
-- The views define the numbers that gnumonic's reports show. Query them
-- first, and read the tables when no view answers the question.
--
-- Every view covers only the units in scope: the units that --scope and
-- --except select, or all units when neither is given. The table `build`
-- describes the whole build.
--
-- Each view states what one row is and whether rows overlap. You can sum a
-- column over rows that do not overlap. Do not sum over rows that overlap.
--
-- Questions and the views that answer them:
-- - How long did the build take? The table build (wall_ns). How long did
--   its units take, and in which stages? scope_totals, phase_cost.
-- - Which units take longest? Which end last, so that the build waits for
--   them? unit_cost.
-- - Which optimization passes take longest? pass_cost.
-- - Which functions take longest? function_cost; per unit,
--   unit_function_cost.
-- - Which functions do several units process again and again?
--   repeated_functions.
-- - Which templates take longest? template_cost.
-- - Which headers take longest by themselves? header_cost. Together with
--   what they include? header_reach_cost.
-- - Which lines of the source cause the time? caused.
-- - Per file and unit, the time of each file's own code? file_itself.
-- - How complete are the measurements? data_health.
--
-- Column names:
-- - *_ns: a duration in nanoseconds; divide by 1e9 for seconds. start_ns
--   and end_ns are points in time, counted from the start of the build.
-- - preprocess_*: reading files (in C++, also lexing).
-- - parse_*: the rest of GCC's front end: parsing, semantic analysis and
--   template instantiation.
-- - passes_*: time in optimization passes.
-- - optimization_*: the optimization phases as a whole: the passes, garbage
--   collection and the time between passes.
-- - self_*: excluding what is below in a tree. incl_*: including it.
-- - own_*: the time of the thing itself, not of what it includes or
--   requests. Each view states what its own_* adds up.
-- - est_ns: the part of a time that is estimated from samples. It is
--   already included in that time: do not add it.
-- - Other *_est_ns columns (such as self_est_ns): times estimated from
--   samples in full.
-- - samples: the number of samples behind an estimate.
-- - *_units, units: a number of units.

-- One row per file: whether --scope and --except select it.
create view scope_files as
select f.file,                                      -- The file (files.file).
       (select count(*) from scope_paths p where not p.excepted) = 0
         or exists (select 1 from scope_paths p
                    where not p.excepted and (f.path = p.path or starts_with(f.path, p.path || '/'))) as included,
                                                    -- True when the file is under a --scope path, or when no
                                                    -- --scope is given.
       exists (select 1 from scope_paths p
               where p.excepted and (f.path = p.path or starts_with(f.path, p.path || '/'))) as excepted
                                                    -- True when the file is under an --except path.
from files f;

-- The units in scope, selected by their source file: a unit whose source is
-- included and not excepted (see scope_files). Configure checks
-- (units.kind = 'check') are left out, except in `report` and `serve` with
-- --configure-checks. A unit without a source file is in scope only when no
-- --scope is given.
create view scope_source_units as
select r.unit                                       -- The unit (units.unit).
from units r
left join scope_files s on s.file = r.source
where (r.kind = 'build' or (select configure_checks from scope_settings))
  and (case when r.source is null then (select not has_paths from scope_settings)
            else s.included and not s.excepted end);

-- The units in scope: the units of scope_source_units, and the units that
-- build the precompiled headers those units use. Every other view covers
-- these units.
create view scope_units as
select unit from scope_source_units
union
select p.pch_unit from pch_uses p join scope_source_units u on u.unit = p.unit;

-- One row per file of the project. With --scope, these are the files under
-- the --scope paths and not under an --except path; otherwise, the files
-- under the project directory. The sources and precompiled headers of the
-- units that build precompiled headers for the units in scope belong to the
-- project too. Other files, such as system and third-party headers, are
-- outside the project.
create view project_files as
select f.file                                       -- The file (files.file).
from files f
join scope_files s on s.file = f.file
cross join scope_settings c
where (c.everything and starts_with(f.path, c.project_root || '/'))
   or (not c.everything and s.included and not s.excepted
       and (c.has_paths or starts_with(f.path, c.project_root || '/')))
union
select r.source from units r
where r.source is not null
  and r.unit in (select unit from scope_units except select unit from scope_source_units)
union
select r.pch_makes from units r
where r.pch_makes is not null
  and r.unit in (select unit from scope_units except select unit from scope_source_units);

-- A lookup table from each compilation phase (unit_phases.phase) to its
-- stage. The phases setup, output and finish have no stage.
create view phase_stages as
select * from (values ('frontend', 'frontend'), ('lowering', 'optimization'), ('ipa', 'optimization'),
                      ('late_ipa', 'optimization'), ('optimize_codegen', 'optimization')) t(phase, stage);

-- One row per unit: when it ran, how long it took, and how its time splits
-- into stages. Rows do not overlap. preprocess_ns, parse_ns and
-- optimization_ns add up to less than wall_ns, because the phases setup,
-- output and finish belong to no stage. The units that end last determine
-- when the build ends; to find them, order by end_ns descending.
create view unit_cost as
with phases as (
  select p.unit,
         sum(case when g.stage = 'frontend' then p.ns else 0 end) as frontend_ns,
         sum(case when g.stage = 'optimization' then p.ns else 0 end) as optimization_ns,
         sum(p.gc_ns) as gc_ns, sum(p.overhead_ns) as overhead_ns
  from unit_phases p join scope_units s on s.unit = p.unit
  left join phase_stages g on g.phase = p.phase
  group by p.unit
),
read as (
  select i.unit, sum(i.self_ns) as ns from include_nodes i join scope_units s on s.unit = i.unit group by i.unit
)
select r.unit,                                      -- The unit (units.unit).
       r.source,                                    -- Its source file (files.file); null for a unit without one.
       f.path as source_path,                       -- The path of its source file.
       r.variant,                                   -- What distinguishes this compilation when the same source is
                                                    -- compiled more than once (units.variant); otherwise null.
       r.output_dir,                                -- Where the build puts its output (units.output_dir). Tells
                                                    -- apart the targets of a build system.
       r.start_ns,                                  -- When it started, from the start of the build.
       r.end_ns,                                    -- When it ended, from the start of the build.
       r.end_ns - r.start_ns as wall_ns,            -- Its wall time.
       r.share_ns,                                  -- Its share of the build's wall time: each moment is divided
                                                    -- equally among the units that run at that moment.
       r.user_ns + r.sys_ns as cpu_ns,              -- CPU time, user and system.
       r.peak_rss_bytes,                            -- Peak resident memory.
       r.errors,                                    -- True when the compilation ended with errors.
       coalesce(d.ns, 0) as preprocess_ns,          -- Reading files (in C++, also lexing).
       coalesce(p.frontend_ns, 0) - coalesce(d.ns, 0) as parse_ns,
                                                    -- Parsing, semantic analysis and template instantiation. In C,
                                                    -- GCC parses declarations as it reads files, so that time is
                                                    -- in preprocess_ns.
       coalesce(p.optimization_ns, 0) as optimization_ns,
                                                    -- The optimization phases.
       coalesce(p.gc_ns, 0) as gc_ns,               -- Garbage collection. Already included in the stages above.
       coalesce(p.overhead_ns, 0) as overhead_ns    -- gnumonic's own time. Already included in the stages above.
from units r
join scope_units s on s.unit = r.unit
left join files f on f.file = r.source
left join phases p on p.unit = r.unit
left join read d on d.unit = r.unit;

-- One row: the units in scope taken together. Times are sums of the columns
-- of unit_cost.
create view scope_totals as
select (select count(*) from scope_units) as units, -- The number of units in scope.
       (select count(*) from unit_cost where errors) as failed_units,
                                                    -- Units that ended with errors.
       (select coalesce(sum(wall_ns), 0) from unit_cost) as compile_ns,
                                                    -- The units' wall times, summed. With parallel compilation,
                                                    -- this is more than the build's wall time (build.wall_ns).
       (select coalesce(sum(cpu_ns), 0) from unit_cost) as cpu_ns, -- The same column of unit_cost, summed.
       (select coalesce(sum(preprocess_ns), 0) from unit_cost) as preprocess_ns, -- The same column of unit_cost, summed.
       (select coalesce(sum(parse_ns), 0) from unit_cost) as parse_ns, -- The same column of unit_cost, summed.
       (select coalesce(sum(optimization_ns), 0) from unit_cost) as optimization_ns, -- The same column of unit_cost, summed.
       (select coalesce(sum(gc_ns), 0) from unit_cost) as gc_ns, -- The same column of unit_cost, summed.
       (select coalesce(sum(overhead_ns), 0) from unit_cost) as overhead_ns, -- The same column of unit_cost, summed.
       (select coalesce(max(peak_rss_bytes), 0) from unit_cost) as max_peak_rss_bytes,
                                                    -- The largest peak memory of a single unit.
       (select count(*) from scope_units) - (select count(*) from scope_source_units) as precompiled,
                                                    -- Units in scope only because they build precompiled headers
                                                    -- that other units in scope use.
       (select count(*) from units r where r.kind = 'build' and r.unit not in (select unit from scope_units)) as other_units,
                                                    -- Units of the build outside the scope, configure checks not
                                                    -- counted.
       (select coalesce(sum(r.end_ns - r.start_ns), 0) from units r
         where r.kind = 'build' and r.unit not in (select unit from scope_units)) as other_ns,
                                                    -- Their wall times, summed.
       (select count(*) from units r where r.kind = 'check' and r.unit not in (select unit from scope_units)) as check_units,
                                                    -- Configure checks outside the scope.
       (select coalesce(sum(r.end_ns - r.start_ns), 0) from units r
         where r.kind = 'check' and r.unit not in (select unit from scope_units)) as check_ns; -- Their wall times, summed.

-- One row per GCC version: how many units it compiled.
create view compiler_units as
select c.version,                                   -- GCC's version.
       count(*) as units                            -- Units it compiled.
from units r join scope_units s on s.unit = r.unit join compilers c on c.compiler = r.compiler
group by c.version;

-- One row per compilation phase (see unit_phases): the units' time in that
-- phase, summed. Rows do not overlap; they add up to the units' wall times.
create view phase_cost as
select p.phase,                                     -- The phase.
       min(p.phase_order) as phase_order,           -- Its order in compilation, from 0.
       sum(p.ns) as ns                              -- Time in the phase, summed over the units.
from unit_phases p join scope_units s on s.unit = p.unit
group by p.phase;

-- One row per place in GCC's optimization pass pipeline (see pass_nodes).
-- One pass name can appear at several places; to total a pass by name, sum
-- self_ns grouped by name. Rows do not overlap in self_ns, and overlap in
-- incl_ns.
create view pass_cost as
with ran as (
  select r.pass, sum(r.self_ns) as self_ns, sum(r.count) as count, count(distinct r.unit) as units
  from unit_passes r join scope_units s on s.unit = r.unit
  group by r.pass
),
nested as (
  select c.ancestor as pass, sum(r.self_ns) as incl_ns
  from pass_closure c join ran r on r.pass = c.pass
  group by c.ancestor
)
select n.pass,                                      -- The place in the pipeline (pass_nodes.pass).
       n.name,                                      -- The pass name.
       n.occurrence,                                -- Tells apart places with the same name under one parent.
       n.parent,                                    -- The pass list or pass that this one is nested in.
       coalesce(r.self_ns, 0) as self_ns,           -- Time excluding nested passes.
       d.incl_ns,                                   -- Time including nested passes.
       coalesce(r.count, 0) as count,               -- How many times it ran, over all units.
       coalesce(r.units, 0) as units                -- Units that ran it.
from nested d
join pass_nodes n on n.pass = d.pass
left join ran r on r.pass = d.pass;

-- One row per top-level GCC timevar (-ftime-report), summed over the units
-- that reported timevars. The total and the phase timevars are left out.
-- Rows overlap: one timevar can run inside another (for example, name
-- lookup during template instantiation). Empty unless timevars were
-- collected (see `gnumonic --timevars`; GCC 15 and later by default).
create view timevar_cost as
select ltrim(t.name, '|') as name,                  -- The timevar.
       sum(t.incl_wall_ns) as wall_ns,              -- Wall time, including nested timevars.
       sum(t.ggc_bytes) as ggc_bytes                -- Bytes allocated in GCC's heap while it was active.
from timevars t join scope_units s on s.unit = t.unit
where t.parent is null and t.name <> 'TOTAL' and not starts_with(t.name, 'phase ')
group by ltrim(t.name, '|');

-- One row per function per unit (a row of unit_functions): the time the unit
-- spent on the function itself. A function's clones (.isra, .constprop) are
-- separate rows. All times are measured. Rows do not overlap.
create view unit_function_cost as
select f.unit,                                      -- The unit.
       f.row,                                       -- The row of unit_functions in that unit.
       f.function,                                  -- The function (functions.function).
       case when f.body_kind <> 'template' then coalesce(f.self_body_ns, 0) else 0 end as parse_ns,
                                                    -- Parsing its body. Zero for a template's definition: only
                                                    -- the bodies of its instances count.
       f.passes_ns,                                 -- Optimization passes on it.
       case when f.body_kind <> 'template' then coalesce(f.self_body_ns, 0) else 0 end + f.passes_ns as own_ns
                                                    -- parse_ns + passes_ns.
from unit_functions f
join scope_units s on s.unit = f.unit
where f.passes_ns > 0 or (f.self_body_ns is not null and f.body_kind <> 'template');

-- One row per function: unit_function_cost summed over the units. Rows do
-- not overlap.
create view function_cost as
select c.function,                                  -- The function (functions.function).
       min(d.name) as name,                         -- Its name.
       min(d.file) as file,                         -- Where it is defined (files.file).
       min(d.line) as line,                         -- The line of its definition.
       sum(c.parse_ns) as parse_ns,                 -- Parsing its body.
       sum(c.passes_ns) as passes_ns,               -- Optimization passes on it.
       sum(c.own_ns) as own_ns,                     -- parse_ns + passes_ns.
       count(distinct c.unit) as units              -- Units that parsed or optimized it. When more than one, each
                                                    -- of them does the same work again: see repeated_functions.
from unit_function_cost c
join functions d on d.function = c.function
group by c.function;

-- One row per function that more than one unit parses or optimizes: each of
-- those units does the same work again. The work has three parts, counted
-- separately: parsing the body (parse_*); the optimization passes before
-- all_passes (early_*), which GCC runs on every function body that a unit
-- can see, so that it can inline the function; and all_passes (output_*),
-- which optimizes and generates the code of a copy of the function that the
-- unit outputs. Ways to leave this work to one unit differ in the parts
-- they remove from the other units. Defining the function in one .cpp file
-- removes all three. `extern template` with an explicit instantiation in one
-- .cpp file removes only output: the other units still parse the body and
-- run the early passes. Rows do not overlap.
create view repeated_functions as
with parsed as (
  select function, count(distinct unit) as units, sum(parse_ns) as ns, max(parse_ns) as most
  from unit_function_cost where parse_ns > 0 group by function
),
per_unit as (
  select f.function, f.unit, sum(f.passes_ns - f.output_ns) as early_ns, sum(f.output_ns) as output_ns
  from unit_functions f join scope_units s on s.unit = f.unit
  group by f.function, f.unit
),
early as (
  select function, count(*) as units, sum(early_ns) as ns, max(early_ns) as most
  from per_unit where early_ns > 0 group by function
),
output as (
  select function, count(*) as units, sum(output_ns) as ns, max(output_ns) as most
  from per_unit where output_ns > 0 group by function
)
select d.function,                                  -- The function (functions.function).
       d.name,                                      -- Its name.
       d.body_kind,                                 -- 'instance' for an instance of a template; 'source' or 'other'
                                                    -- for a function defined outside or inside a class.
       d.file,                                      -- Where it is defined (files.file).
       d.line,                                      -- The line of its definition.
       coalesce(p.units, 0) as parse_units,         -- Units that parse its body.
       coalesce(p.ns, 0) as parse_ns,               -- Parsing its body, summed over those units.
       coalesce(e.units, 0) as early_units,         -- Units that run the early passes on it.
       coalesce(e.ns, 0) as early_ns,               -- The early passes, summed over those units.
       coalesce(o.units, 0) as output_units,        -- Units that output a copy of it.
       coalesce(o.ns, 0) as output_ns,              -- all_passes on it, summed over those units.
       coalesce(p.ns - p.most, 0) + coalesce(e.ns - e.most, 0) + coalesce(o.ns - o.most, 0) as repeat_ns
                                                    -- The time that one unit doing the work would save: in each
                                                    -- part, the sum minus the largest unit's time, added up.
from functions d
left join parsed p on p.function = d.function
left join early e on e.function = d.function
left join output o on o.function = d.function
where p.units > 1 or e.units > 1 or o.units > 1;

-- One row per template: the time spent on its instances. Parsing is
-- estimated from samples taken where the instances are requested;
-- optimization is measured. Rows do not overlap in self_est_ns and
-- passes_ns, and overlap in incl_est_ns: the instances of one template
-- request instances of others.
create view template_cost as
with nodes as (
  select r.unit, r.node, r.est_ns, i.template
  from request_nodes r
  join scope_units s on s.unit = r.unit
  join instances i on i.instance = r.instance
),
below as (
  select distinct i.template, c.unit, c.node
  from request_closure c
  join scope_units s on s.unit = c.unit
  join request_nodes a on a.unit = c.unit and a.node = c.ancestor
  join instances i on i.instance = a.instance
),
with_requests as (
  select b.template, sum(d.est_ns) as incl_est_ns, sum(d.samples) as samples
  from below b join request_nodes d on d.unit = b.unit and d.node = b.node
  where d.kind <> 'file'
  group by b.template
),
own as (
  select template, sum(est_ns) as self_est_ns from nodes group by template
),
made as (
  select i.template, m.unit, m.instance
  from unit_instances m join scope_units s on s.unit = m.unit join instances i on i.instance = m.instance
),
in_units as (
  select template, count(distinct unit) as units from (
    select template, unit from made union select template, unit from nodes
  ) u group by template
),
passes as (
  select d.template, sum(f.passes_ns) as passes_ns
  from unit_functions f join scope_units s on s.unit = f.unit join functions d on d.function = f.function
  group by d.template
),
placed as (
  -- Where most units have one of its instances; of one with none made, where
  -- one is matched.
  select template, file from (
    select i.template, i.file,
           row_number() over (partition by i.template
                              order by count(distinct m.unit) desc, f.path nulls first, i.line) as rank
    from (select instance from made
          union
          select r.instance from request_nodes r join scope_units s on s.unit = r.unit
          where r.instance is not null) c
    join instances i on i.instance = c.instance
    left join made m on m.instance = i.instance
    left join files f on f.file = i.file
    group by i.template, i.instance, i.file, f.path, i.line
  ) p where rank = 1
)
select t.template,                                  -- The template (templates.template).
       t.name,                                      -- Its name, without template arguments.
       o.self_est_ns,                               -- Parsing its instances, excluding the instances they request
                                                    -- in turn. Estimated from samples.
       w.incl_est_ns,                               -- Parsing its instances, including all they request. A request
                                                    -- counts once, even when the template is on its way more than
                                                    -- once. Estimated from samples.
       w.samples,                                   -- The samples behind incl_est_ns.
       coalesce(p.passes_ns, 0) as passes_ns,       -- Optimization passes on its instances that are functions.
                                                    -- Measured.
       u.units,                                     -- Units that request or make its instances.
       (select count(distinct m.instance) from made m where m.template = t.template) as instances,
                                                    -- Its distinct instances that the units make.
       pl.file                                      -- Where it is defined (files.file): where most units have one
                                                    -- of its instances.
from templates t
join own o on o.template = t.template
join with_requests w on w.template = t.template
join in_units u on u.template = t.template
left join passes p on p.template = t.template
left join placed pl on pl.template = t.template;

-- One row per file per unit: the time the unit spent on the file's own code,
-- that is, the bodies of the functions defined in the file and its
-- declarations outside of bodies. Template instances that the file's lines
-- request are not included: they count where they are first requested (see
-- caused). Only C++ units record parsing by file; for other units, only
-- passes_ns is present. Rows do not overlap.
create view file_itself as
select t.unit,                                      -- The unit.
       t.file,                                      -- The file (files.file).
       sum(t.parse_ns) as parse_ns,                 -- Parsing its function bodies (measured) and its declarations
                                                    -- (estimated from samples taken outside bodies).
       sum(t.est_ns) as est_ns,                     -- The estimated part of parse_ns.
       sum(t.samples) as samples,                   -- The samples behind est_ns.
       sum(t.passes_ns) as passes_ns                -- Optimization passes on the functions defined in it.
from (
  select w.unit, w.file, w.parse_ns, 0 as est_ns, 0 as samples, w.passes_ns
  from report.unit_function_places w
  where w.itself
  union all
  select q.unit, p.place_file as file, q.outside_est_ns as parse_ns, q.outside_est_ns as est_ns,
         q.outside_samples as samples, 0 as passes_ns
  from request_nodes q
  join report.request_places p on p.unit = q.unit and p.node = q.node
  where p.place_file is not null and not p.on_instance and q.outside_samples > 0
) t
join scope_units s on s.unit = t.unit
group by t.unit, t.file;

-- One row per header that the project includes directly, that is, from the
-- source of a unit or from a project file: the time spent on the header
-- itself, summed over the units. The header can be inside or outside the
-- project (see project_files). Sources of units are not listed. The time
-- excludes what the header includes; see header_reach_cost for that. Rows do
-- not overlap.
create view header_cost as
with read as (
  select i.unit, i.node, i.parent, i.file, i.self_ns
  from include_nodes i join scope_units s on s.unit = i.unit
),
sources as (
  select r.source as file from units r join scope_units s on s.unit = r.unit where r.source is not null
),
by_project as (
  select distinct c.file
  from read c left join read p on p.unit = c.unit and p.node = c.parent
  where c.parent is null or p.file in (select file from project_files)
),
headers as (
  select r.file, sum(r.self_ns) as preprocess_ns, count(distinct r.unit) as units
  from read r join files f on f.file = r.file
  where not starts_with(f.path, '<')
  group by r.file
),
itself as (
  select file, sum(parse_ns) as parse_ns, sum(est_ns) as est_ns, sum(samples) as samples,
         sum(passes_ns) as passes_ns
  from file_itself group by file
)
select h.file,                                      -- The header (files.file).
       f.path,                                      -- Its path.
       h.preprocess_ns,                             -- Reading it (in C++, also lexing), excluding the files it
                                                    -- includes.
       coalesce(i.parse_ns, 0) as parse_ns,         -- Parsing its own code, as in file_itself.
       coalesce(i.est_ns, 0) as est_ns,             -- The estimated part of parse_ns.
       coalesce(i.samples, 0) as samples,           -- The samples behind est_ns.
       coalesce(i.passes_ns, 0) as passes_ns,       -- Optimization passes on the functions defined in it.
       h.preprocess_ns + coalesce(i.parse_ns, 0) + coalesce(i.passes_ns, 0) as own_ns,
                                                    -- preprocess_ns + parse_ns + passes_ns.
       h.units,                                     -- Units that read it.
       f.bytes                                      -- Its size.
from headers h
join files f on f.file = h.file
left join itself i on i.file = h.file
where h.file in (select file from by_project)
  and h.file not in (select file from sources);

-- One row per header of header_cost: the time spent on the header and on
-- the files it brings in, summed over the units. In each unit, the header
-- brings in the files reachable through its #include directives. These
-- include directives that read nothing because the file had already been
-- read (include guard or #pragma once), so such a file counts for every
-- header that includes it. The time is therefore what including the header
-- brings in, not what removing it would save. Rows overlap, because headers
-- bring in the same files: do not sum them.
create view header_reach_cost as
with leads as (
  select r.file, count(distinct r.below) as files
  from include_reach r join scope_units s on s.unit = r.unit
  group by r.file
)
select c.file,                                      -- The header (files.file).
       f.path,                                      -- Its path.
       count(*) as units,                           -- Units that read it.
       l.files,                                     -- Files it brings in over those units, itself included.
       sum(c.preprocess_ns) as preprocess_ns,       -- Reading those files.
       sum(c.parse_ns) as parse_ns,                 -- Parsing their own code, as in file_itself.
       sum(c.passes_ns) as passes_ns,               -- Optimization passes on the functions defined in them.
       sum(c.preprocess_ns + c.parse_ns + c.passes_ns) as incl_ns
                                                    -- preprocess_ns + parse_ns + passes_ns.
from report.unit_reach_cost c
join leads l on l.file = c.file
join files f on f.file = c.file
where c.file in (select file from header_cost)
group by c.file, f.path, l.files;

-- One row: what makes the measurements of the units incomplete. When
-- untimed_bodies and pass_mismatch_units are zero, every function body and
-- pass was timed.
create view data_health as
select
  (select coalesce(sum(h.bodies_dropped + h.bodies_unmatched + h.bodies_open), 0)
     from unit_health h join scope_units s on s.unit = h.unit) as untimed_bodies,
                                                    -- Function bodies whose parsing time is in no body: their start
                                                    -- or end was not seen, or an enclosing body ended first.
  (select coalesce(sum(h.bodies_dropped_ns), 0) from unit_health h join scope_units s on s.unit = h.unit) as untimed_ns,
                                                    -- The time of the bodies dropped because an enclosing body
                                                    -- ended first.
  (select count(*) from unit_health h join scope_units s on s.unit = h.unit where h.stale_pass_frames > 0)
    as pass_mismatch_units,
                                                    -- Units in which a pass stayed open after its function was
                                                    -- discarded. Their pass times are less precise.
  (select count(*) from units r join scope_units s on s.unit = r.unit where r.timevar_status = 'read') as timevar_units,
                                                    -- Units whose GCC timevars were read.
  (select count(*) from units r join scope_units s on s.unit = r.unit where r.timevar_status = 'unread') as unread_timevars; -- Units whose timevars are in a format gnumonic cannot read.

-- One row per project file that changed while the build read it. The
-- session does not keep the text of these files.
create view changed_files as
select distinct f.file                              -- The file (files.file).
from (
  select i.file from include_nodes i join scope_units s on s.unit = i.unit
  union
  select r.source from units r join scope_units s on s.unit = r.unit where r.source is not null
) read
join files f on f.file = read.file
where f.kept = 'changed' and f.file in (select file from project_files);

-- One row per unit, stage and place in the source: the compile time that the
-- code at that place caused. Parsing ('parse') is measured in function
-- bodies and estimated from samples outside them; optimization ('passes') is
-- measured per function. Rows do not overlap.
create view caused as
select f.unit,                                      -- The unit.
       'parse' as phase,                            -- 'parse' or 'passes'.
       w.file,                                      -- The file of the place (files.file). Null when GCC reports no
                                                    -- place, for example for work at the end of a unit.
       w.function,                                  -- The function whose body contains the place; for part
                                                    -- 'itself', the function itself.
       w.line,                                      -- The line of the place. Null for part 'declarations'.
       case when w.itself then 'itself' else 'request' end as part,
                                                    -- 'itself': a function's own body or passes. 'request': what the
                                                    -- line requests from templates, along path. 'declarations':
                                                    -- parsing the file's code outside function bodies.
       q.path_id as path,                           -- For part 'request', the way from the line to the instance
                                                    -- (request_nodes.path_id). Null when the time is at the line
                                                    -- itself.
       w.parse_ns as ns,                            -- The time.
       cast(0 as bigint) as est_ns,                 -- The estimated part of ns.
       cast(0 as bigint) as samples                 -- The samples behind est_ns.
from unit_functions f
join report.unit_function_places w on w.unit = f.unit and w.row = f.row
left join request_nodes q on q.unit = f.unit and q.node = f.request_node
where w.parse_ns > 0 and w.file is not null
union all
select q.unit, 'parse', p.place_file, p.place_function,
       case when q.kind = 'file' then null else p.place_line end,
       case when q.kind = 'file' then 'declarations' else 'request' end,
       case when p.on_instance then q.path_id end as path,
       q.outside_est_ns as ns, q.outside_est_ns as est_ns, q.outside_samples as samples
from request_nodes q
join report.request_places p on p.unit = q.unit and p.node = q.node
where q.outside_est_ns > 0
union all
select f.unit, 'passes', w.file, w.function, w.line,
       case when w.itself then 'itself' else 'request' end,
       q.path_id as path, w.passes_ns as ns, cast(0 as bigint) as est_ns, cast(0 as bigint) as samples
from unit_functions f
join report.unit_function_places w on w.unit = f.unit and w.row = f.row
left join request_nodes q on q.unit = f.unit and q.node = f.request_node
where w.passes_ns > 0 and w.file is not null;
