-- SPDX-License-Identifier: Apache-2.0
--
-- What the numbers of gnumonic's reports are, as views over the tables: what
-- one asks of, and what the reports show. A view says what its rows are and
-- whether they overlap. Every view is of the report's units (scope_units): of
-- the whole build, the table build tells. Standard SQL only, so that other
-- engines (DuckDB) give the same results.
--
-- Words: self_* is without what is below in a tree, incl_* with it; own_* is
-- what is of a thing itself (its view tells what that sums), not what it
-- brings in or requests. preprocess_* is reading files (in C++ also lexing),
-- parse_* the rest of GCC's frontend phase (parsing, semantic analysis,
-- instantiating templates), passes_* what the optimization passes took,
-- optimization_* the phases of optimization (the passes, collecting garbage,
-- and what is between them). est_ns is the part of a row's time (its ns,
-- parse_ns) estimated from samples: it is in that time, not to be added to
-- it; other *_est_ns (self_est_ns) are times all estimated from samples.

-- Of every file, whether it is in the paths the report is of (included, by
-- --scope; all are without any) and in those it leaves out (excepted, by
-- --except).
create view scope_files as
select f.file,
       (select count(*) from scope_paths p where not p.excepted) = 0
         or exists (select 1 from scope_paths p
                    where not p.excepted and (f.path = p.path or starts_with(f.path, p.path || '/'))) as included,
       exists (select 1 from scope_paths p
               where p.excepted and (f.path = p.path or starts_with(f.path, p.path || '/'))) as excepted
from files f;

-- The units the report is of by their source: those whose source is in the
-- scope, but configure checks unless asked for. A unit without a source is
-- only in a report of everything.
create view scope_source_units as
select r.unit
from units r
left join scope_files s on s.file = r.source
where (r.kind = 'build' or (select configure_checks from scope_settings))
  and (case when r.source is null then (select not has_paths from scope_settings)
            else s.included and not s.excepted end);

-- The units the report is of: those of its sources (scope_source_units), and
-- the units that make the precompiled headers they use.
create view scope_units as
select unit from scope_source_units
union
select p.pch_unit from pch_uses p join scope_source_units u on u.unit = p.unit;

-- The files of the project: in the scope's paths (or, with none, below the
-- project's directory), and the sources and precompiled headers of the units
-- that make what its units use, wherever they are.
create view project_files as
select f.file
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

-- The phases of compiling by the stage they are of: 'frontend' (reading
-- files and parsing) or 'optimization'; the others (setup, output, finish)
-- are of neither. Not of units: what the views join to tell the stages.
create view phase_stages as
select * from (values ('frontend', 'frontend'), ('lowering', 'optimization'), ('ipa', 'optimization'),
                      ('late_ipa', 'optimization'), ('optimize_codegen', 'optimization')) t(phase, stage);

-- The report's units with when they started and ended (from the start of the
-- build, as in units), their wall time, their share of the build's wall
-- time, CPU time and peak memory, and their time by stage: reading files
-- (preprocess_ns), parsing (parse_ns: in C, where GCC parses as it reads,
-- parsing the declarations is in preprocess_ns), the phases of optimization;
-- with collecting garbage and gnumonic's own time in them. Rows do not
-- overlap. The units that end last are what the build waits for at its end
-- (order by end_ns desc).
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
select r.unit, r.start_ns, r.end_ns, r.end_ns - r.start_ns as wall_ns, r.share_ns, r.user_ns + r.sys_ns as cpu_ns, r.peak_rss_bytes,
       r.errors, coalesce(d.ns, 0) as preprocess_ns, coalesce(p.frontend_ns, 0) - coalesce(d.ns, 0) as parse_ns,
       coalesce(p.optimization_ns, 0) as optimization_ns, coalesce(p.gc_ns, 0) as gc_ns,
       coalesce(p.overhead_ns, 0) as overhead_ns
from units r
join scope_units s on s.unit = r.unit
left join phases p on p.unit = r.unit
left join read d on d.unit = r.unit;

-- The report's units together: one row. How many, how many failed, their
-- wall time, CPU time and time by stage summed (see unit_cost), the largest
-- peak memory; how many make precompiled headers its units use; and the
-- units and configure checks it leaves out, with their wall time.
create view scope_totals as
select (select count(*) from scope_units) as units,
       (select count(*) from unit_cost where errors) as failed_units,
       (select coalesce(sum(wall_ns), 0) from unit_cost) as compile_ns,
       (select coalesce(sum(cpu_ns), 0) from unit_cost) as cpu_ns,
       (select coalesce(sum(preprocess_ns), 0) from unit_cost) as preprocess_ns,
       (select coalesce(sum(parse_ns), 0) from unit_cost) as parse_ns,
       (select coalesce(sum(optimization_ns), 0) from unit_cost) as optimization_ns,
       (select coalesce(sum(gc_ns), 0) from unit_cost) as gc_ns,
       (select coalesce(sum(overhead_ns), 0) from unit_cost) as overhead_ns,
       (select coalesce(max(peak_rss_bytes), 0) from unit_cost) as max_peak_rss_bytes,
       (select count(*) from scope_units) - (select count(*) from scope_source_units) as precompiled,
       (select count(*) from units r where r.kind = 'build' and r.unit not in (select unit from scope_units)) as other_units,
       (select coalesce(sum(r.end_ns - r.start_ns), 0) from units r
         where r.kind = 'build' and r.unit not in (select unit from scope_units)) as other_ns,
       (select count(*) from units r where r.kind = 'check' and r.unit not in (select unit from scope_units)) as check_units,
       (select coalesce(sum(r.end_ns - r.start_ns), 0) from units r
         where r.kind = 'check' and r.unit not in (select unit from scope_units)) as check_ns;

-- Versions of GCC and how many of the report's units each made.
create view compiler_units as
select c.version, count(*) as units
from units r join scope_units s on s.unit = r.unit join compilers c on c.compiler = r.compiler
group by c.version;

-- The report's units' time by phase of compiling. Rows do not overlap.
create view phase_cost as
select p.phase, min(p.phase_order) as phase_order, sum(p.ns) as ns
from unit_phases p join scope_units s on s.unit = p.unit
group by p.phase;

-- The optimization passes, each where it is in the pipeline (one name can
-- be in several places): its time without the passes nested in it
-- (self_ns: rows do not overlap), with them (incl_ns: rows overlap), how
-- many times it ran and in how many units. By name, sum self_ns.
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
select n.pass, n.name, n.occurrence, n.parent, coalesce(r.self_ns, 0) as self_ns, d.incl_ns,
       coalesce(r.count, 0) as count, coalesce(r.units, 0) as units
from nested d
join pass_nodes n on n.pass = d.pass
left join ran r on r.pass = d.pass;

-- GCC's timevars at the top of each unit's report (but the total and the
-- phases), summed over the units that reported them. They overlap: name
-- lookup happens during template instantiation, say.
create view timevar_cost as
select ltrim(t.name, '|') as name, sum(t.incl_wall_ns) as wall_ns, sum(t.ggc_bytes) as ggc_bytes
from timevars t join scope_units s on s.unit = t.unit
where t.parent is null and t.name <> 'TOTAL' and not starts_with(t.name, 'phase ')
group by ltrim(t.name, '|');

-- Of each of the report's units, the functions by their own time in it:
-- parsing their bodies (parse_ns; not of a template's definition,
-- which is no code yet) and the optimization passes' on them (passes_ns); a
-- row of unit_functions each (a function's clones are rows of their own).
-- Measured, and rows do not overlap.
create view unit_function_cost as
select f.unit, f.row, f.function,
       case when f.body_kind <> 'template' then coalesce(f.self_body_ns, 0) else 0 end as parse_ns,
       f.passes_ns,
       case when f.body_kind <> 'template' then coalesce(f.self_body_ns, 0) else 0 end + f.passes_ns as own_ns
from unit_functions f
join scope_units s on s.unit = f.unit
where f.passes_ns > 0 or (f.self_body_ns is not null and f.body_kind <> 'template');

-- Functions by their own time (see unit_function_cost) over the report's
-- units; in how many units (more than one: each does it again, see
-- repeated_functions); where they are defined. Measured, and rows do not
-- overlap.
create view function_cost as
select c.function, min(d.name) as name, min(d.file) as file, min(d.line) as line,
       sum(c.parse_ns) as parse_ns, sum(c.passes_ns) as passes_ns, sum(c.own_ns) as own_ns,
       count(distinct c.unit) as units
from unit_function_cost c
join functions d on d.function = c.function
group by c.function;

-- Functions that several units process, each doing it again: parsing the
-- body (parse_units, parse_ns) and optimizing it (passes_units, passes_ns),
-- summed over those units; and how much of that one unit would not take
-- (repeat_ns): in each, all but its heaviest unit's. That is an instance of a
-- template (body_kind 'instance'), which `extern template` and an explicit
-- instantiation in one .cpp leave to one unit, or a function defined in a
-- header ('source', 'other'), whose body in a .cpp leaves it to one. Only
-- those that several units parse or optimize. Rows do not overlap.
create view repeated_functions as
with parsed as (
  select function, count(distinct unit) as units, sum(parse_ns) as ns, max(parse_ns) as most
  from unit_function_cost where parse_ns > 0 group by function
),
optimized as (
  select function, count(distinct unit) as units, sum(passes_ns) as ns, max(passes_ns) as most
  from unit_function_cost where passes_ns > 0 group by function
)
select d.function, d.name, d.body_kind, d.file, d.line,
       coalesce(p.units, 0) as parse_units, coalesce(p.ns, 0) as parse_ns,
       coalesce(o.units, 0) as passes_units, coalesce(o.ns, 0) as passes_ns,
       coalesce(p.ns - p.most, 0) + coalesce(o.ns - o.most, 0) as repeat_ns
from functions d
left join parsed p on p.function = d.function
left join optimized o on o.function = d.function
where p.units > 1 or o.units > 1;

-- Templates by what processing their instances takes: parsing at their
-- requests, estimated from samples (self_est_ns: without what they
-- request; incl_est_ns and samples: with it, each request counted once
-- however often the template is on its way), and optimizing those that are
-- functions, measured (passes_ns); in how many units, of how many instances,
-- where defined. Rows do not overlap in self_est_ns and passes_ns.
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
select t.template, t.name, o.self_est_ns, w.incl_est_ns, w.samples,
       coalesce(p.passes_ns, 0) as passes_ns, u.units,
       (select count(distinct m.instance) from made m where m.template = t.template) as instances,
       pl.file
from templates t
join own o on o.template = t.template
join with_requests w on w.template = t.template
join in_units u on u.template = t.template
left join passes p on p.template = t.template
left join placed pl on pl.template = t.template;

-- Of each node of request_nodes, where its way starts in the source: the
-- place at the top (its file and line, and the innermost function whose body
-- that line is in), and whether an instance is on the way from the top to
-- it, itself included (else it is of the place's file itself). Only the top
-- of a way is a place or a file: below it, all are instances.
create view request_places as
select q.unit, q.node, r.file as place_file, case when r.file is not null then r.line end as place_line,
       r.function as place_function, q.node <> q.root_node or q.instance is not null as on_instance
from request_nodes q
join scope_units s on s.unit = q.unit
join request_nodes r on r.unit = q.unit and r.node = q.root_node;

-- Of each function of each unit (a row of unit_functions), where its body and
-- optimization are told: where the code is that caused it. Of an instance,
-- where it is requested first: the place at the top of its way, its line and
-- the innermost function around (request_places). Of any other, where it is
-- defined, and the function itself (itself). A function's rows go by one of
-- them: the first with a request, else the first with a body; a copy GCC made
-- (.isra, .constprop) by its function's. None of one with no body and no
-- optimization. With what is told there: parsing its body (parse_ns, only of
-- units that tell requests: in others parsing is not told by places)
-- and optimizing it (passes_ns).
create view unit_function_places as
with mains as (
  select f.unit, f.function,
         coalesce(min(case when f.request_node is not null then f.row end),
                  min(case when f.self_body_ns is not null then f.row end)) as row
  from unit_functions f join scope_units s on s.unit = f.unit
  group by f.unit, f.function
),
placed as (
  select f.unit, f.row, f.self_body_ns is not null or f.passes_ns > 0 as told,
         a.request_node is not null as requested, a.file as defined_in, a.function,
         p.place_file, p.place_line, p.place_function, p.on_instance,
         -- Written so, not as case ... else 0: DataFusion 56 then tells the
         -- column apart as nullable when planned and not when unit.
         coalesce(case when r.requests then f.self_body_ns end, 0) as parse_ns, f.passes_ns
  from unit_functions f
  join scope_units s on s.unit = f.unit
  join units r on r.unit = f.unit
  left join mains m on m.unit = f.unit and m.function = f.function
  join unit_functions a on a.unit = f.unit and a.row = coalesce(m.row, f.row)
  left join request_places p on p.unit = a.unit and p.node = a.request_node
)
select unit, row,
       case when not told then null when requested then place_file else defined_in end as file,
       case when told and requested and on_instance then place_line end as line,
       case when not told then null when requested then case when on_instance then place_function end
            else function end as function,
       case when not told then false when requested then not on_instance and place_file is not null
            else defined_in is not null end as itself,
       parse_ns, passes_ns
from placed;

-- Of each file and unit: what is of the file itself, as including it brings it
-- (not the instances its lines request, which are where they are requested
-- first): parsing its functions' bodies, measured, and at
-- its declarations, estimated from samples outside of bodies (parse_ns, est_ns
-- of it estimated from samples); and optimizing its functions (passes_ns). Of
-- units whose parsing is told by files (C++); in others only optimizing.
-- Rows do not overlap.
create view file_itself as
select t.unit, t.file, sum(t.parse_ns) as parse_ns, sum(t.est_ns) as est_ns, sum(t.samples) as samples,
       sum(t.passes_ns) as passes_ns
from (
  select w.unit, w.file, w.parse_ns, 0 as est_ns, 0 as samples, w.passes_ns
  from unit_function_places w
  where w.itself
  union all
  select q.unit, p.place_file as file, q.outside_est_ns as parse_ns, q.outside_est_ns as est_ns,
         q.outside_samples as samples, 0 as passes_ns
  from request_nodes q
  join request_places p on p.unit = q.unit and p.node = q.node
  where p.place_file is not null and not p.on_instance and q.outside_samples > 0
) t
join scope_units s on s.unit = t.unit
group by t.unit, t.file;

-- Headers the project includes (by a unit's source or a file of the project),
-- its own and from outside of it (project_files tells), by their own time: reading them (preprocess_ns, without what they
-- include), what file_itself has of them (parse_ns, est_ns of it estimated
-- from samples; passes_ns), and all of it (own_ns); summed over the report's
-- units; in how many units; their size. Rows do not overlap.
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
select h.file, h.preprocess_ns, coalesce(i.parse_ns, 0) as parse_ns, coalesce(i.est_ns, 0) as est_ns,
       coalesce(i.samples, 0) as samples, coalesce(i.passes_ns, 0) as passes_ns,
       h.preprocess_ns + coalesce(i.parse_ns, 0) + coalesce(i.passes_ns, 0) as own_ns,
       h.units, f.bytes
from headers h
join files f on f.file = h.file
left join itself i on i.file = h.file
where h.file in (select file from by_project)
  and h.file not in (select file from sources);

-- The headers of header_cost with what they bring: each, and the files
-- reached from its #include directives (also by those that read nothing: a
-- file read before under its guard counts here too), with all that is of
-- them, summed over the report's units: reading them (preprocess_ns),
-- parsing and optimizing what is of them (parse_ns, passes_ns, as in
-- file_itself), and all of it (total_ns); in how many units, how many files
-- (itself among them). What including it brings, not what leaving it out
-- would save. Rows overlap: headers bring the same files; do not add them up.
create view header_reach_cost as
with leads as (
  select r.file, count(distinct r.below) as files
  from include_reach r join scope_units s on s.unit = r.unit
  group by r.file
)
select c.file, count(*) as units, l.files, sum(c.preprocess_ns) as preprocess_ns,
       sum(c.parse_ns) as parse_ns, sum(c.passes_ns) as passes_ns,
       sum(c.preprocess_ns + c.parse_ns + c.passes_ns) as total_ns
from report.unit_reach_cost c
join leads l on l.file = c.file
where c.file in (select file from header_cost)
group by c.file, l.files;

-- What makes the measurements less than whole: one row.
create view data_health as
select
  (select coalesce(sum(h.bodies_dropped + h.bodies_unmatched + h.bodies_open), 0)
     from unit_health h join scope_units s on s.unit = h.unit) as untimed_bodies,
  (select coalesce(sum(h.bodies_dropped_ns), 0) from unit_health h join scope_units s on s.unit = h.unit) as untimed_ns,
  (select count(*) from unit_health h join scope_units s on s.unit = h.unit where h.stale_pass_frames > 0)
    as pass_mismatch_units,
  (select count(*) from units r join scope_units s on s.unit = r.unit where r.timevar_status = 'read') as timevar_units,
  (select count(*) from units r join scope_units s on s.unit = r.unit where r.timevar_status = 'unread') as unread_timevars;

-- Files of the project that changed while the build read them: not kept.
create view changed_files as
select distinct f.file
from (
  select i.file from include_nodes i join scope_units s on s.unit = i.unit
  union
  select r.source from units r join scope_units s on s.unit = r.unit where r.source is not null
) read
join files f on f.file = read.file
where f.kept = 'changed' and f.file in (select file from project_files);

-- The compile time of the report's units by where in the source the code is
-- that caused it, in parsing ('parse': function bodies, measured, and
-- what samples tell outside of them, estimated) and in optimization
-- ('passes': the passes on each function). Each row is placed: a function's
-- own body or passes ('itself', the function itself), what a line requests
-- (the way from it, path, of request_nodes; a line without one is the line's
-- own), or what a file declares outside of bodies ('declarations', no line).
-- What GCC tells no place of (at the end of a unit, say) has no file.
create view caused as
select f.unit, 'parse' as phase, w.file, w.function, w.line,
       case when w.itself then 'itself' else 'request' end as part,
       q.path_id as path, w.parse_ns as ns, cast(0 as bigint) as est_ns, cast(0 as bigint) as samples
from unit_functions f
join unit_function_places w on w.unit = f.unit and w.row = f.row
left join request_nodes q on q.unit = f.unit and q.node = f.request_node
where w.parse_ns > 0 and w.file is not null
union all
select q.unit, 'parse', p.place_file, p.place_function,
       case when q.kind = 'file' then null else p.place_line end,
       case when q.kind = 'file' then 'declarations' else 'request' end,
       case when p.on_instance then q.path_id end as path,
       q.outside_est_ns as ns, q.outside_est_ns as est_ns, q.outside_samples as samples
from request_nodes q
join request_places p on p.unit = q.unit and p.node = q.node
where q.outside_est_ns > 0
union all
select f.unit, 'passes', w.file, w.function, w.line,
       case when w.itself then 'itself' else 'request' end,
       q.path_id as path, w.passes_ns as ns, cast(0 as bigint) as est_ns, cast(0 as bigint) as samples
from unit_functions f
join unit_function_places w on w.unit = f.unit and w.row = f.row
left join request_nodes q on q.unit = f.unit and q.node = f.request_node
where w.passes_ns > 0 and w.file is not null;
