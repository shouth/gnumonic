-- SPDX-License-Identifier: Apache-2.0
--
-- What gnumonic shapes what the pages show from, by name: the lists
-- (db/lists.rs), the trees of compile time and of requests (db/flame.rs),
-- the include map (db/includes.rs). Not asked by the pages themselves.
-- Parameters as in queries.sql.

-- name: phases
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int))
select p.phase, min(p.phase_order) as phase_order, sum(p.ns) as ns
from run_phases p join picked s on s.run = p.run
group by p.phase
order by phase_order;

-- name: compile_parts
-- What of the compile time no file of the source is the cause of, by phase
-- ('front', 'back'): reading files (preprocessing, of the project's files and
-- the others), garbage collection, gnumonic's own, what samples do not divide,
-- and passes on whole units.
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
read as (
  select i.run, i.file, i.self_ns
  from include_nodes i join picked s on s.run = i.run
),
phases as (
  select p.run, case when p.phase = 'frontend' then 'front' else 'back' end as phase, p.gc_ns, p.overhead_ns
  from run_phases p join picked s on s.run = p.run
  where p.phase in ('frontend', 'lowering', 'ipa', 'late_ipa', 'optimize_codegen')
),
whole as (
  select p.run, p.self_ns - coalesce(f.ns, 0) as ns
  from run_passes p
  join picked s on s.run = p.run
  left join (select run, pass, sum(ns) as ns from function_passes group by run, pass) f
    on f.run = p.run and f.pass = p.pass
)
select 'front' as phase, case when n.project then 'project headers' else 'headers from outside' end as part,
       sum(r.self_ns) as ns, count(distinct r.run) as units
from read r join file_names n on n.file = r.file
group by 1, 2
union all
select phase, 'garbage collection', sum(gc_ns), count(distinct case when gc_ns > 0 then run end) from phases group by phase
union all
select phase, 'gnumonic', sum(overhead_ns), count(distinct case when overhead_ns > 0 then run end) from phases group by phase
union all
select 'front', 'not divided', sum(r.undivided_ns), count(distinct case when r.undivided_ns > 0 then r.run end)
from runs r join picked s on s.run = r.run
union all
select 'back', 'passes on whole units', sum(ns), count(distinct run) from whole where ns > 0;

-- name: caused_files
-- What each file of the source is the cause of in a phase ($phase: 'front' or
-- 'back'): see the view caused.
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
-- By run first: the runs are then counted, not told apart.
by_run as (
  select c.file, c.run, sum(c.ns) as ns, sum(c.est_ns) as est_ns, sum(c.samples) as samples
  from caused c join picked k on k.run = c.run
  where c.phase = $phase
  group by c.file, c.run
),
by_file as (
  select file, sum(ns) as ns, sum(est_ns) as est_ns, sum(samples) as samples, count(*) as units
  from by_run group by file
)
select cast(c.file as varchar) as file, coalesce(sp.spelled, n.display, '?') as name, coalesce(n.project, false) as project,
       coalesce(f.path, '?') = '?' as nowhere, c.ns, c.est_ns, c.samples, c.units
from by_file c
left join file_names n on n.file = c.file
left join files f on f.file = c.file
left join file_spelled sp on sp.file = c.file;

-- name: whole_passes
-- The passes' time on whole units, not on one function: of a pass, its own
-- time but what it took on functions. Of one run ($run), or of all ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
on_functions as (
  select f.run, f.pass, sum(f.ns) as ns
  from function_passes f join picked s on s.run = f.run
  group by f.run, f.pass
)
select cast(p.pass as varchar) as pass, sum(p.self_ns - coalesce(f.ns, 0)) as ns
from run_passes p
join picked s on s.run = p.run
left join on_functions f on f.run = p.run and f.pass = p.pass
group by p.pass
having sum(p.self_ns - coalesce(f.ns, 0)) > 0;

-- name: include_tree
-- What a run ($run) read by #include, in the order it read them: each read
-- of a file below the one whose directive read it, with what it includes.
select i.node, i.parent, cast(i.file as varchar) as file, n.display as name, n.project, i.incl_ns
from include_nodes i
join file_names n on n.file = i.file
where i.run = cast($run as int)
order by i.node;

-- name: include_edges
-- The includes the project's files have (see the view include_edges), and
-- whether the file included is of the project.
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int))
select e.edge, cast(e.from_file as varchar) as from_file, cast(e.to_file as varchar) as to_file,
       n.project as to_project
from include_edges e join file_names n on n.file = e.to_file
where e.edge in (
  select e.edge from include_directives d
  join picked s on s.run = d.run
  join include_edges e on e.from_file = d.from_file and e.to_file = d.to_file
)
order by e.edge;

-- name: include_edge_runs
-- In which runs each include is, and whether there it read the file.
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int))
select d.run, e.edge, bool_or(d.read) as read
from include_directives d
join picked s on s.run = d.run
join include_edges e on e.from_file = d.from_file and e.to_file = d.to_file
group by d.run, e.edge;

-- name: include_files
-- The files of the include map: their names, a file from outside as the
-- project includes it most (<vector>), and their time. Of a source, its runs'
-- (without garbage collection and gnumonic's own); of a header, the front
-- end's for it (but the instances its lines request) and optimizing its
-- functions, itself (own) and with what is below it (value). back_* are
-- optimization's part.
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
map as (
  select e.from_file as file from include_edges e join include_directives d on d.from_file = e.from_file and d.to_file = e.to_file join picked s on s.run = d.run
  union
  select e.to_file from include_edges e join include_directives d on d.from_file = e.from_file and d.to_file = e.to_file join picked s on s.run = d.run
),
own as (
  select run, file, sum(front_ns) as front_ns, sum(back_ns) as back_ns from (
    select i.run, i.file, i.self_ns as front_ns, 0 as back_ns from include_nodes i join picked s on s.run = i.run
    union all
    select t.run, t.file, t.front_ns, t.passes_ns from file_itself t join picked s on s.run = t.run
  ) x group by run, file
),
itself as (
  select file, sum(front_ns) as front_ns, sum(back_ns) as back_ns from own group by file
),
below as (
  select r.file, sum(o.front_ns) as front_ns, sum(o.back_ns) as back_ns
  from include_reach r
  join own o on o.run = r.run and o.file = r.below
  where r.file in (select file from map) and r.run in (select run from picked)
  group by r.file
),
runs_of as (
  select r.source as file,
         sum(p.ns - p.gc_ns - p.overhead_ns) as ns,
         sum(case when p.phase in ('lowering', 'ipa', 'late_ipa', 'optimize_codegen') then p.ns - p.gc_ns - p.overhead_ns else 0 end) as back_ns,
         count(distinct r.run) as units
  from runs r join picked s on s.run = r.run join run_phases p on p.run = r.run
  where r.source is not null
  group by r.source
)
select cast(m.file as varchar) as file, n.display as name,
       sp.spelled,
       u.file is not null as source,
       coalesce(u.ns, b.front_ns + b.back_ns, 0) as value,
       coalesce(u.ns, i.front_ns + i.back_ns, 0) as own,
       coalesce(u.back_ns, b.back_ns, 0) as back,
       coalesce(u.back_ns, i.back_ns, 0) as back_own
from map m
join file_names n on n.file = m.file
left join runs_of u on u.file = m.file
left join itself i on i.file = m.file
left join below b on b.file = m.file
left join file_spelled sp on sp.file = m.file;

-- name: file_groups
-- Where the preprocessor found each file (files.found_in), as reports show
-- paths: for lists to be filtered by the groups of files, and directories in
-- them.
select cast(f.file as varchar) as file, n.display as path,
       case when f.found_in is null then null
            when starts_with(f.found_in, c.project_root || '/') then substr(f.found_in, character_length(c.project_root) + 2)
            when f.found_in = c.project_root then '.'
            else f.found_in end as found_in,
       f.found_system
from files f
join file_names n on n.file = f.file
cross join scope_settings c;

-- name: functions
-- Functions by their time: the front end's in their bodies and optimizing
-- them, summed over runs; and the code they were compiled to.
with code as (
  select f.function, sum(f.insns) as insns, count(distinct case when f.insns > 0 then f.run end) as code_units,
         sum(f.inlined_insns) as inlined_insns, sum(f.inlined_copies) as inlined_copies,
         count(distinct case when f.inlined_copies > 0 then f.run end) as inlined_units
  from run_functions f join scope_runs s on s.run = f.run
  group by f.function
)
select cast(c.function as varchar) as function, c.name, cast(c.file_id as varchar) as file,
       c.front_ns, c.passes_ns, c.units,
       coalesce(k.insns, 0) as insns, coalesce(k.code_units, 0) as code_units,
       coalesce(k.inlined_insns, 0) as inlined_insns, coalesce(k.inlined_copies, 0) as inlined_copies,
       coalesce(k.inlined_units, 0) as inlined_units
from function_cost c left join code k on k.function = c.function;

-- name: templates
-- Templates by the front end's time in their instances (estimated from
-- samples, without the instances they request) and optimizing those that are
-- functions; est_ns and samples are with what they request.
select cast(t.template as varchar) as template, t.name, cast(f.file as varchar) as file,
       t.own_est_ns, t.est_ns, t.samples, t.passes_ns, t.units, t.instances
from template_cost t
left join file_names f on f.display = t.file;

-- name: headers
-- Headers by what is of them alone, over the runs: the front end's (reading
-- them, their functions' bodies, what they declare; est_ns of it estimated)
-- and optimizing their functions; one from outside also as the project
-- includes it (<vector>).
select cast(h.file as varchar) as file, h.path, sp.spelled, h.front_ns, h.est_ns, h.est_samples, h.passes_ns, h.units
from header_cost h
left join file_spelled sp on sp.file = h.file;

-- name: request_lines
-- The lines that request instances of templates first, by what that brings
-- in over the runs: the instances and all they request in turn, in the front
-- end (est_ns of it estimated) and optimizing them.
with lines as (
  select c.file, c.line,
         sum(case when c.phase = 'front' then c.ns else 0 end) as front_ns,
         sum(case when c.phase = 'back' then c.ns else 0 end) as back_ns,
         sum(c.est_ns) as est_ns, sum(c.samples) as samples, count(distinct c.run) as units,
         min(c.function) as function
  from caused c
  where c.part = 'request' and c.line is not null
  group by c.file, c.line
)
select cast(l.file as varchar) as file, n.display as path, l.line, t.text, d.name as function,
       l.front_ns, l.back_ns, l.est_ns, l.samples, l.units
from lines l
join file_names n on n.file = l.file
left join source_lines t on t.file = l.file and t.line = l.line
left join functions d on d.function = l.function;

-- name: passes
-- Each pass of the pipeline that ran, over the runs: alone, with the passes
-- nested in it, and how many times it ran; with the passes it is in, from
-- the pass list down.
with ran as (
  select r.pass, sum(r.self_ns) as self_ns, sum(r.count) as runs
  from run_passes r join scope_runs s on s.run = r.run
  group by r.pass
),
nested as (
  select c.ancestor as pass, sum(r.self_ns) as incl_ns
  from pass_closure c join ran r on r.pass = c.pass
  group by c.ancestor
),
named as (
  select pass, name || case when occurrence > 1 then ' #' || cast(occurrence as varchar) else '' end as name, parent
  from pass_nodes
),
within as (
  select c.pass, string_agg(a.name, ' / ' order by c.distance desc) as within
  from pass_closure c join named a on a.pass = c.ancestor
  where c.distance > 0
  group by c.pass
)
select cast(n.pass as varchar) as pass, n.name, p.name as parent, w.within, r.self_ns, d.incl_ns, r.runs
from ran r
join nested d on d.pass = r.pass
join named n on n.pass = r.pass
join named p on p.pass = n.parent
join within w on w.pass = r.pass
where r.runs > 0 or d.incl_ns > 0;

-- name: function_requests
-- What a function ($function) requests over the runs: the instances its
-- lines request first, and, of an instance, those requested while it was;
-- each way (path) with the one above it (parent, null at the top), its own
-- time in the front end (est_ns of it estimated) and optimization.
with mine as (
  select f.run, f.request_node as node
  from run_functions f join scope_runs s on s.run = f.run
  where f.function = cast($function as bigint) and f.request_node is not null
),
nodes as (
  select q.run, q.node, q.parent, q.path_id, q.instance, q.outside_est_ns, q.outside_samples,
         q.parent in (select m.node from mine m where m.run = q.run) as top
  from request_nodes q join request_closure c on c.run = q.run and c.node = q.node
  join mine m on m.run = c.run and m.node = c.ancestor
  where c.distance > 0
  union all
  select q.run, q.node, q.parent, q.path_id, q.instance, q.outside_est_ns, q.outside_samples,
         not p.on_instance as top
  from request_nodes q
  join scope_runs s on s.run = q.run
  join request_nodes p on p.run = q.run and p.node = q.parent
  where q.place_function = cast($function as bigint) and q.on_instance
),
ways as (
  select n.path_id, min(case when n.top then null else p.path_id end) as parent, min(n.instance) as instance,
         sum(n.outside_est_ns + coalesce(b.front_ns, 0)) as front_ns, sum(n.outside_est_ns) as est_ns,
         sum(n.outside_samples) as samples, sum(coalesce(b.back_ns, 0)) as back_ns, count(distinct n.run) as units
  from nodes n
  left join request_nodes p on p.run = n.run and p.node = n.parent
  left join node_bodies b on b.run = n.run and b.node = n.node
  group by n.path_id
)
select cast(w.path_id as varchar) as path, cast(w.parent as varchar) as parent, cast(w.instance as varchar) as instance,
       i.kind, i.name, i.arguments, cast(i.template as varchar) as template,
       w.front_ns, w.est_ns, w.samples, w.back_ns, w.units
from ways w left join instances i on i.instance = w.instance;

-- name: template_requests
-- What a template's ($template) instances request over the runs: below its
-- outermost instances in each run (an instance of it in another of it is
-- that one's); as function_requests.
with mine as (
  select q.run, q.node
  from request_nodes q
  join scope_runs s on s.run = q.run
  join instances i on i.instance = q.instance
  where i.template = cast($template as bigint) and q.fold_node = q.node
),
nodes as (
  select q.run, q.node, q.parent, q.path_id, q.instance, q.outside_est_ns, q.outside_samples,
         q.parent in (select m.node from mine m where m.run = q.run) as top
  from request_nodes q join request_closure c on c.run = q.run and c.node = q.node
  join mine m on m.run = c.run and m.node = c.ancestor
  where c.distance > 0
),
ways as (
  select n.path_id, min(case when n.top then null else p.path_id end) as parent, min(n.instance) as instance,
         sum(n.outside_est_ns + coalesce(b.front_ns, 0)) as front_ns, sum(n.outside_est_ns) as est_ns,
         sum(n.outside_samples) as samples, sum(coalesce(b.back_ns, 0)) as back_ns, count(distinct n.run) as units
  from nodes n
  left join request_nodes p on p.run = n.run and p.node = n.parent
  left join node_bodies b on b.run = n.run and b.node = n.node
  group by n.path_id
)
select cast(w.path_id as varchar) as path, cast(w.parent as varchar) as parent, cast(w.instance as varchar) as instance,
       i.kind, i.name, i.arguments, cast(i.template as varchar) as template,
       w.front_ns, w.est_ns, w.samples, w.back_ns, w.units
from ways w left join instances i on i.instance = w.instance;

-- name: line_requests
-- What a line ($file, $line) requests over the runs, by the way to it; as
-- function_requests.
with nodes as (
  select q.run, q.node, q.parent, q.path_id, q.instance, q.outside_est_ns, q.outside_samples,
         not p.on_instance as top
  from request_nodes q
  join scope_runs s on s.run = q.run
  join request_nodes p on p.run = q.run and p.node = q.parent
  where q.place_file = cast($file as bigint) and q.place_line = cast($line as int) and q.on_instance
),
ways as (
  select n.path_id, min(case when n.top then null else p.path_id end) as parent, min(n.instance) as instance,
         sum(n.outside_est_ns + coalesce(b.front_ns, 0)) as front_ns, sum(n.outside_est_ns) as est_ns,
         sum(n.outside_samples) as samples, sum(coalesce(b.back_ns, 0)) as back_ns, count(distinct n.run) as units
  from nodes n
  left join request_nodes p on p.run = n.run and p.node = n.parent
  left join node_bodies b on b.run = n.run and b.node = n.node
  group by n.path_id
)
select cast(w.path_id as varchar) as path, cast(w.parent as varchar) as parent, cast(w.instance as varchar) as instance,
       i.kind, i.name, i.arguments, cast(i.template as varchar) as template,
       w.front_ns, w.est_ns, w.samples, w.back_ns, w.units
from ways w left join instances i on i.instance = w.instance;
