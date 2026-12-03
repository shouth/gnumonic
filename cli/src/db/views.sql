-- SPDX-License-Identifier: Apache-2.0
--
-- What the numbers of gnumonic's reports are, as views over the tables: the
-- text report and the HTML report show these, and only these. A view says
-- what its rows are and whether they overlap.
-- Standard SQL only, so that other engines (DuckDB) give the same results.

-- Whether a file is in the paths the report is of and not in those it leaves
-- out: of every file.
create view scope_files as
select f.file,
       (select count(*) from scope_paths p where not p.exclude) = 0
         or exists (select 1 from scope_paths p
                    where not p.exclude and (f.path = p.path or starts_with(f.path, p.path || '/'))) as included,
       exists (select 1 from scope_paths p
               where p.exclude and (f.path = p.path or starts_with(f.path, p.path || '/'))) as excluded
from files f;

-- The units the report is of: runs whose source is in the scope, but
-- configure checks unless asked for. A run without a source is only in a
-- report of everything.
create view scope_units as
select r.run
from runs r
left join scope_files s on s.file = r.source
where (r.kind = 'unit' or (select configure_checks from scope_settings))
  and (case when r.source is null then (select not has_paths from scope_settings)
            else s.included and not s.excluded end);

-- The runs the report is of: its units, and the runs that make the
-- precompiled headers they use.
create view scope_runs as
select run from scope_units
union
select p.pch_run from pch_uses p join scope_units u on u.run = p.run;

-- The files of the project: in the scope's paths (or, with none, below the
-- project's directory), and the sources and precompiled headers of the runs
-- that make what its units use, wherever they are.
create view project_files as
select f.file
from files f
join scope_files s on s.file = f.file
cross join scope_settings c
where (c.everything and starts_with(f.path, c.project_root || '/'))
   or (not c.everything and s.included and not s.excluded
       and (c.has_paths or starts_with(f.path, c.project_root || '/')))
union
select r.source from runs r
where r.source is not null
  and r.run in (select run from scope_runs except select run from scope_units)
union
select r.pch_makes from runs r
where r.pch_makes is not null
  and r.run in (select run from scope_runs except select run from scope_units);

-- Files as reports show them: relative to the project's directory when below
-- it; and whether they are of the project.
create view file_names as
select f.file,
       case when starts_with(f.path, c.project_root || '/')
            then substr(f.path, character_length(c.project_root) + 2)
            else f.path end as display,
       f.file in (select file from project_files) as project
from files f
cross join scope_settings c;

-- Runs as reports name them: the source as shown, with what tells compiles of
-- the same source apart; a run without a source by its compiler and pid.
create view run_names as
select r.run,
       coalesce(n.display, '<' || coalesce(c.frontend, '?') || ' pid ' || cast(r.pid as varchar) || '>')
         || coalesce(' [' || r.variant || ']', '') as name
from runs r
left join file_names n on n.file = r.source
left join compilers c on c.compiler = r.compiler;

-- The build as a whole: one row. Runs and the sums of their times are of the
-- runs the report is of; busy_ns, the parallelism and the memory of runs at
-- once are of all runs of the build.
create view build_overview as
select b.wall_ns, b.finished, b.exit_code, b.exit_signal, b.cpus, b.ccache,
       b.busy_ns, b.max_parallelism, b.max_concurrent_rss_bytes,
       case when b.busy_ns = 0 then 0.0 else cast(b.runs_wall_ns as double) / b.busy_ns end as average_parallelism,
       (select count(*) from scope_runs) as runs,
       (select count(*) from runs r join scope_runs s on s.run = r.run where r.errors) as failed_runs,
       (select coalesce(sum(r.end_ns - r.start_ns), 0) from runs r join scope_runs s on s.run = r.run) as compile_ns,
       (select coalesce(sum(r.user_ns + r.sys_ns), 0) from runs r join scope_runs s on s.run = r.run) as cpu_ns,
       (select coalesce(sum(r.gc_ns), 0) from runs r join scope_runs s on s.run = r.run) as gc_ns,
       (select coalesce(max(r.peak_rss_bytes), 0) from runs r join scope_runs s on s.run = r.run) as max_peak_rss_bytes,
       (select coalesce(sum(p.ns), 0) from run_phases p join scope_runs s on s.run = p.run
         where p.phase = 'frontend') as front_ns,
       (select coalesce(sum(p.ns), 0) from run_phases p join scope_runs s on s.run = p.run
         where p.phase in ('lowering', 'ipa', 'late_ipa', 'optimize_codegen')) as optimization_ns,
       (select count(*) from scope_runs) - (select count(*) from scope_units) as precompiled,
       (select count(*) from runs r where r.kind = 'unit' and r.run not in (select run from scope_runs)) as other_runs,
       (select coalesce(sum(r.end_ns - r.start_ns), 0) from runs r
         where r.kind = 'unit' and r.run not in (select run from scope_runs)) as other_ns,
       (select count(*) from runs r where r.kind = 'check' and r.run not in (select run from scope_runs)) as check_runs,
       (select coalesce(sum(r.end_ns - r.start_ns), 0) from runs r
         where r.kind = 'check' and r.run not in (select run from scope_runs)) as check_ns,
       (select count(*) from unreadable_records) as unreadable_records
from build b;

-- Versions of GCC and how many of the report's runs each made.
create view compiler_runs as
select c.version, count(*) as runs
from runs r join scope_runs s on s.run = r.run join compilers c on c.compiler = r.compiler
group by c.version;

-- The report's runs with their wall time, share of the build's wall time,
-- front end and peak memory. Rows do not overlap.
create view unit_cost as
select r.run, n.name, r.end_ns - r.start_ns as wall_ns, r.share_ns,
       r.user_ns + r.sys_ns as cpu_ns, r.peak_rss_bytes, r.errors, p.ns as front_ns
from runs r
join scope_runs s on s.run = r.run
join run_names n on n.run = r.run
left join run_phases p on p.run = r.run and p.phase = 'frontend';

-- The report's runs' time by phase of compiling. Rows do not overlap.
create view phase_cost as
select p.phase, min(p.phase_order) as phase_order, sum(p.ns) as ns
from run_phases p join scope_runs s on s.run = p.run
group by p.phase;

-- Optimization passes by name, over the instances of each in the pipeline:
-- their self time, and in how many runs. Rows do not overlap.
create view pass_cost as
select n.name, sum(r.self_ns) as self_ns, count(distinct r.run) as units
from run_passes r
join scope_runs s on s.run = r.run
join pass_nodes n on n.pass = r.pass
group by n.name;

-- GCC's timevars at the top of each run's report (but the total and the
-- phases), summed over the runs that reported them. They overlap: name
-- lookup happens during template instantiation, say.
create view timevar_cost as
select ltrim(t.name, '|') as name, sum(t.incl_wall_ns) as wall_ns, sum(t.ggc_bytes) as ggc_bytes
from timevars t join scope_runs s on s.run = t.run
where t.parent is null and t.name <> 'TOTAL' and not starts_with(t.name, 'phase ')
group by ltrim(t.name, '|');

-- Functions by their own time: the front end's in their bodies (but template
-- definitions) and the optimization passes' on them, summed over the
-- report's runs; in how many runs; where they are defined. Measured, and
-- rows do not overlap.
create view function_cost as
select f.function, min(d.name) as name, min(n.display) as file, min(d.file) as file_id,
       sum(case when f.body_kind <> 'template' then coalesce(f.body_ns, 0) else 0 end) as front_ns,
       sum(f.passes_ns) as passes_ns,
       sum(case when f.body_kind <> 'template' then coalesce(f.body_ns, 0) else 0 end) + sum(f.passes_ns) as own_ns,
       count(distinct f.run) as units
from run_functions f
join scope_runs s on s.run = f.run
join functions d on d.function = f.function
left join file_names n on n.file = d.file
where f.passes_ns > 0 or (f.body_ns is not null and f.body_kind <> 'template')
group by f.function;

-- Of the functions' own time, the part in functions that several runs
-- process: the front end's in their bodies where several have a body, and
-- the optimization's where several optimize them. One row.
create view in_several as
select coalesce(sum(ns), 0) as ns from (
  select sum(f.body_ns) as ns
  from run_functions f join scope_runs s on s.run = f.run
  where f.body_ns is not null and f.body_kind <> 'template'
  group by f.function having count(distinct f.run) > 1
  union all
  select sum(f.passes_ns) as ns
  from run_functions f join scope_runs s on s.run = f.run
  where f.passes_ns > 0
  group by f.function having count(distinct f.run) > 1
) t;

-- Templates by what processing their instances takes: the front end's time
-- at their requests, estimated from samples (own_est_ns: without what they
-- request; est_ns and samples: with it, each request counted once however
-- often the template is on its way), and optimizing those that are
-- functions, measured (passes_ns); in how many runs, of how many instances,
-- where defined. Rows do not overlap in own_est_ns and passes_ns.
create view template_cost as
with nodes as (
  select r.run, r.node, r.est_ns, i.template
  from request_nodes r
  join scope_runs s on s.run = r.run
  join instances i on i.instance = r.instance
),
below as (
  select distinct i.template, c.run, c.node
  from request_closure c
  join scope_runs s on s.run = c.run
  join request_nodes a on a.run = c.run and a.node = c.ancestor
  join instances i on i.instance = a.instance
),
with_requests as (
  select b.template, sum(d.est_ns) as est_ns, sum(d.samples) as samples
  from below b join request_nodes d on d.run = b.run and d.node = b.node
  where d.what <> 'file'
  group by b.template
),
own as (
  select template, sum(est_ns) as own_est_ns from nodes group by template
),
made as (
  select i.template, m.run, m.instance
  from run_instances m join scope_runs s on s.run = m.run join instances i on i.instance = m.instance
),
units as (
  select template, count(distinct run) as units from (
    select template, run from made union select template, run from nodes
  ) u group by template
),
passes as (
  select d.template, sum(f.passes_ns) as passes_ns
  from run_functions f join scope_runs s on s.run = f.run join functions d on d.function = f.function
  group by d.template
),
placed as (
  -- Where most runs have one of its instances; of one with none made, where
  -- one is matched.
  select template, file from (
    select i.template, n.display as file,
           row_number() over (partition by i.template
                              order by count(distinct m.run) desc, n.display nulls first, i.line) as rank
    from (select instance from made
          union
          select r.instance from request_nodes r join scope_runs s on s.run = r.run
          where r.instance is not null) c
    join instances i on i.instance = c.instance
    left join made m on m.instance = i.instance
    left join file_names n on n.file = i.file
    group by i.template, i.instance, n.display, i.line
  ) p where rank = 1
)
select t.template, t.name, o.own_est_ns, w.est_ns, w.samples,
       coalesce(p.passes_ns, 0) as passes_ns, u.units,
       (select count(distinct m.instance) from made m where m.template = t.template) as instances,
       pl.file
from templates t
join own o on o.template = t.template
join with_requests w on w.template = t.template
join units u on u.template = t.template
left join passes p on p.template = t.template
left join placed pl on pl.template = t.template;

-- Of each file and run: what is of the file itself, as including it brings it
-- (not the instances its lines request, which are where they are requested
-- first): the front end's time in its functions' bodies, measured, and at
-- its declarations, estimated from samples outside of bodies; and optimizing
-- its functions. Of runs whose front end is told by files (C++); in others
-- only optimizing. Rows do not overlap.
create view file_itself as
select run, file, sum(front_ns) as front_ns, sum(est_ns) as est_ns, sum(samples) as samples,
       sum(passes_ns) as passes_ns
from (
  select f.run, f.placed_file as file,
         case when r.requests then coalesce(f.body_ns, 0) else 0 end as front_ns,
         0 as est_ns, 0 as samples, f.passes_ns
  from run_functions f join runs r on r.run = f.run
  where f.placed_itself
  union all
  select q.run, q.place_file as file, q.outside_est_ns as front_ns, q.outside_est_ns as est_ns,
         q.outside_samples as samples, 0 as passes_ns
  from request_nodes q
  where q.place_file is not null and not q.on_instance and q.outside_samples > 0
) t
group by run, file;

-- Headers the project includes (by a unit's source or a file of the project),
-- by their own cost: preprocessing them (without what they include), what
-- file_itself has of them, and optimizing their functions; summed over the
-- report's runs; in how many runs; their size. front_ns is preprocessing and
-- the front end's, est_ns the part of it estimated from est_samples. Rows do
-- not overlap.
create view header_cost as
with read as (
  select i.run, i.node, i.parent, i.file, i.own_ns
  from include_nodes i join scope_runs s on s.run = i.run
),
sources as (
  select r.source as file from runs r join scope_runs s on s.run = r.run where r.source is not null
),
by_project as (
  select distinct c.file
  from read c left join read p on p.run = c.run and p.node = c.parent
  where c.parent is null or p.file in (select file from project_files)
),
headers as (
  select r.file, sum(r.own_ns) as own_ns, count(distinct r.run) as units
  from read r join files f on f.file = r.file
  where not starts_with(f.path, '<')
  group by r.file
),
itself as (
  select t.file, sum(t.front_ns) as front_ns, sum(t.est_ns) as est_ns, sum(t.samples) as samples,
         sum(t.passes_ns) as passes_ns
  from file_itself t join scope_runs s on s.run = t.run
  group by t.file
)
select h.file, n.display as path,
       h.own_ns + coalesce(i.front_ns, 0) as front_ns,
       coalesce(i.est_ns, 0) as est_ns, coalesce(i.samples, 0) as est_samples,
       coalesce(i.passes_ns, 0) as passes_ns, h.units, f.bytes
from headers h
join files f on f.file = h.file
join file_names n on n.file = h.file
left join itself i on i.file = h.file
where h.file in (select file from by_project)
  and h.file not in (select file from sources);

-- What makes the measurements less than whole: one row.
create view data_health as
select
  (select coalesce(sum(h.bodies_dropped + h.bodies_unmatched + h.bodies_open), 0)
     from run_health h join scope_runs s on s.run = h.run) as untimed_bodies,
  (select coalesce(sum(h.bodies_dropped_ns), 0) from run_health h join scope_runs s on s.run = h.run) as untimed_ns,
  (select count(*) from run_health h join scope_runs s on s.run = h.run where h.stale_pass_frames > 0)
    as pass_mismatch_runs,
  (select coalesce(sum(p.own_ns), 0) from run_phases p join scope_runs s on s.run = p.run) as own_ns,
  (select count(*) from runs r join scope_runs s on s.run = r.run where r.timevars = 'read') as timevar_runs,
  (select count(*) from runs r join scope_runs s on s.run = r.run where r.timevars = 'unread') as unread_timevars;

-- Files of the project that changed while the build read them: not kept.
create view changed_files as
select distinct n.display
from (
  select i.file from include_nodes i join scope_runs s on s.run = i.run
  union
  select r.source from runs r join scope_runs s on s.run = r.run where r.source is not null
) read
join files f on f.file = read.file
join file_names n on n.file = f.file
where f.kept = 'changed' and n.project;

-- The compile time of the report's runs by where in the source the code is
-- that caused it, in the front end ('front': function bodies, measured, and
-- what samples tell outside of them, estimated) and in optimization ('back':
-- the passes on each function). Each row is placed: a function's own body or
-- passes ('itself', the function itself), what a line requests (the way from
-- it, path, of request_nodes; a line without one is the line's own), or what
-- a file declares outside of bodies ('declarations', no line). What GCC
-- tells no place of (at the end of a unit, say) has no file.
create view caused as
select f.run, 'front' as phase, f.placed_file as file, f.placed_function as function,
       f.placed_line as line,
       case when f.placed_itself then 'itself' else 'request' end as part,
       q.path_id as path, f.body_ns as ns, cast(0 as bigint) as est_ns, cast(0 as bigint) as samples
from run_functions f
join runs r on r.run = f.run
join scope_runs s on s.run = f.run
left join request_nodes q on q.run = f.run and q.node = f.request_node
where r.requests and f.body_ns > 0 and f.placed_file is not null
union all
select q.run, 'front', q.place_file, q.place_function, q.place_line,
       case when q.what = 'file' then 'declarations' else 'request' end,
       case when q.on_instance then q.path_id end as path,
       q.outside_est_ns as ns, q.outside_est_ns as est_ns, q.outside_samples as samples
from request_nodes q
join scope_runs s on s.run = q.run
where q.outside_est_ns > 0
union all
select f.run, 'back', f.placed_file, f.placed_function, f.placed_line,
       case when f.placed_itself then 'itself' else 'request' end,
       q.path_id as path, f.passes_ns as ns, cast(0 as bigint) as est_ns, cast(0 as bigint) as samples
from run_functions f
join scope_runs s on s.run = f.run
left join request_nodes q on q.run = f.run and q.node = f.request_node
where f.passes_ns > 0 and f.placed_file is not null;

-- The includes the project's files have, over the report's runs, numbered:
-- what the include map draws.
create view include_edges as
with e as (
  select distinct d.from_file, d.to_file
  from include_directives d
  join scope_runs s on s.run = d.run
  join project_files p on p.file = d.from_file
  where d.to_file is not null and d.from_file <> d.to_file
)
select cast(row_number() over (order by from_file, to_file) - 1 as int) as edge, from_file, to_file
from e;

-- Files from outside of the project as #include <...> names them most in the
-- report's runs (<vector>): shorter than their paths.
create view file_spelled as
with spellings as (
  select d.to_file as file, d.spelled, count(*) as n
  from include_directives d join scope_runs s on s.run = d.run
  where d.angle and d.to_file is not null
  group by d.to_file, d.spelled
)
select t.file, '<' || t.spelled || '>' as spelled
from (
  select file, spelled, row_number() over (partition by file order by n desc, spelled) as k from spellings
) t
join file_names n on n.file = t.file
where t.k = 1 and not n.project;

-- Of each node of request_nodes, the bodies of the functions processed for
-- it (in the front end, of runs that tell requests) and their optimization.
create view node_bodies as
select f.run, f.request_node as node,
       sum(case when r.requests then coalesce(f.body_ns, 0) else 0 end) as front_ns, sum(f.passes_ns) as back_ns
from run_functions f join runs r on r.run = f.run
where f.request_node is not null
group by f.run, f.request_node;

-- The nodes of request_nodes on an instance's way, with the way above each
-- (parent_path, null below a place): the trees by place, as they are merged
-- over runs.
create view request_ways as
select q.run, q.node, q.path_id, case when p.on_instance then p.path_id end as parent_path,
       q.place_file, q.place_line, q.what, q.instance
from request_nodes q
left join request_nodes p on p.run = q.run and p.node = q.parent
where q.on_instance;
