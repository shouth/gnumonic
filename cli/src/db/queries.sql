-- SPDX-License-Identifier: Apache-2.0
--
-- What each page of the HTML report shows, by name. Parameters ($name) tell
-- which unit, function... a page is of; what is shown of it (sorting,
-- filtering, folding) the page does itself, so that a report without a
-- server can have the answers ready. Ids are text: they are 64-bit, more
-- than a JavaScript number holds.

-- name: build
-- The build as a whole, and what makes its measurements less than whole.
select o.*, h.*, b.command, b.cwd, b.timevars as timevars_mode,
       (select project_root from scope_settings) as project_root,
       (select count(*) from changed_files) as changed_files
from build_overview o cross join data_health h cross join build b;

-- name: compilers
select version, runs from compiler_runs order by runs desc, version;

-- name: unmeasured
select version, target, reason from unmeasured_compilers;

-- name: changed_files
select display from changed_files order by display;

-- name: scope
-- What the report is of.
select path, "exclude" from scope_paths;

-- name: runs
-- Every compiler run of the build, also those the report leaves out, when it
-- ran, with its front end and optimization: for the build's timeline.
-- Compiles of a source are told apart by their options.
with parts as (
  select run,
         sum(case when phase = 'frontend' then ns else 0 end) as front_ns,
         sum(case when phase in ('lowering', 'ipa', 'late_ipa', 'optimize_codegen') then ns else 0 end) as back_ns
  from run_phases group by run
)
select cast(r.run as varchar) as run, n.name, cast(r.source as varchar) as source,
       f.display as source_name, array_to_string(r.options, ' ') as options, r.variant,
       r.start_ns, r.end_ns, r.share_ns, r.peak_rss_bytes, r.errors,
       r.run in (select run from scope_runs) as in_report,
       coalesce(p.front_ns, 0) as front_ns, coalesce(p.back_ns, 0) as back_ns
from runs r
join run_names n on n.run = r.run
left join file_names f on f.file = r.source
left join parts p on p.run = r.run
order by r.start_ns, n.name;

-- name: phases
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int))
select p.phase, min(p.phase_order) as phase_order, sum(p.ns) as ns
from run_phases p join picked s on s.run = p.run
group by p.phase
order by phase_order;

-- name: timevars
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int))
select ltrim(t.name, '|') as name, sum(t.incl_wall_ns) as wall_ns, sum(t.ggc_bytes) as ggc_bytes
from timevars t join picked s on s.run = t.run
where t.parent is null and t.name <> 'TOTAL' and not starts_with(t.name, 'phase ')
group by ltrim(t.name, '|')
order by wall_ns desc, name;

-- name: compile_parts
-- What of the compile time no file of the source is the cause of, by phase
-- ('front', 'back'): reading files (preprocessing, of the project's files and
-- the others), garbage collection, gnumonic's own, what samples do not divide,
-- and passes on whole units.
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
read as (
  select i.run, i.file, i.own_ns
  from include_nodes i join picked s on s.run = i.run
),
phases as (
  select p.run, case when p.phase = 'frontend' then 'front' else 'back' end as phase, p.gc_ns, p.own_ns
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
       sum(r.own_ns) as ns, count(distinct r.run) as units
from read r join file_names n on n.file = r.file
group by 1, 2
union all
select phase, 'garbage collection', sum(gc_ns), count(distinct case when gc_ns > 0 then run end) from phases group by phase
union all
select phase, 'gnumonic', sum(own_ns), count(distinct case when own_ns > 0 then run end) from phases group by phase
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

-- name: caused_in_file
-- What a file ($file) is the cause of in a phase ($phase), by function and
-- line: a function's own ('itself'), what a line in it requests ('request',
-- function null outside of functions), and what it declares; with the text
-- of the line.
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
here as (
  select c.part, c.function, c.line, sum(c.ns) as ns, sum(c.est_ns) as est_ns, sum(c.samples) as samples,
         count(distinct c.run) as units
  from caused c join picked k on k.run = c.run
  where c.phase = $phase and c.file = cast($file as bigint)
  group by c.part, c.function, c.line
),
functions_here as (
  select coalesce(c.function, 0) as function, count(distinct c.run) as units
  from caused c join picked k on k.run = c.run
  where c.phase = $phase and c.file = cast($file as bigint) and c.part <> 'declarations'
  group by coalesce(c.function, 0)
)
select h.part, cast(h.function as varchar) as function, d.name as function_name, d.line as function_line,
       coalesce(u.units, 0) as function_units, h.line, l.text, h.ns, h.est_ns, h.samples, h.units
from here h
left join functions d on d.function = h.function
left join functions_here u on u.function = coalesce(h.function, 0)
left join source_lines l on l.file = cast($file as bigint) and l.line = h.line;

-- name: caused_at
-- What a line ($file, $line) requests, over the runs, by the way to it
-- (path; parent, the way above, null at the line): each one's own time in a
-- phase ($phase), and the runs that took it.
-- Of one run ($run), or of all the report's ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
nodes as (
  select q.run, q.path_id, q.parent_path, q.what, q.instance
  from request_ways q join picked s on s.run = q.run
  where q.place_file = cast($file as bigint) and q.place_line = cast($line as int)
),
own as (
  select c.path, sum(c.ns) as ns, sum(c.est_ns) as est_ns, sum(c.samples) as samples
  from caused c join picked k on k.run = c.run
  where c.phase = $phase and c.file = cast($file as bigint) and c.line = cast($line as int) and c.path is not null
  group by c.path
),
-- By run first: the runs are then counted, not told apart.
by_run as (
  select n.path_id, n.run, min(n.parent_path) as parent, min(n.what) as what, min(n.instance) as instance
  from nodes n
  group by n.path_id, n.run
),
ways as (
  select path_id, min(parent) as parent, min(what) as what, min(instance) as instance, count(*) as units
  from by_run
  group by path_id
)
select cast(w.path_id as varchar) as path, cast(w.parent as varchar) as parent, w.what,
       i.kind, i.name, i.arguments, cast(i.template as varchar) as template,
       coalesce(o.ns, 0) as ns, coalesce(o.est_ns, 0) as est_ns, coalesce(o.samples, 0) as samples, w.units
from ways w
left join own o on o.path = w.path_id
left join instances i on i.instance = w.instance;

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
    select i.run, i.file, i.own_ns as front_ns, 0 as back_ns from include_nodes i join picked s on s.run = i.run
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
         sum(p.ns - p.gc_ns - p.own_ns) as ns,
         sum(case when p.phase in ('lowering', 'ipa', 'late_ipa', 'optimize_codegen') then p.ns - p.gc_ns - p.own_ns else 0 end) as back_ns,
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

-- name: run
-- One run ($run): what it compiled and how, with the other compiles of its
-- source in the report.
select cast(r.run as varchar) as run, n.name, cast(r.source as varchar) as source, f.display as source_name,
       r.variant, r.argv, r.start_ns, r.end_ns, r.share_ns, r.user_ns + r.sys_ns as cpu_ns, r.peak_rss_bytes,
       r.errors, r.run in (select run from scope_runs) as in_report,
       (select count(*) from runs o join scope_runs s on s.run = o.run where o.source = r.source) as compiles
from runs r
join run_names n on n.run = r.run
left join file_names f on f.file = r.source
where r.run = cast($run as int);

-- name: include_tree
-- What a run ($run) read by #include, in the order it read them: each read
-- of a file below the one whose directive read it, with what it includes.
select i.node, i.parent, cast(i.file as varchar) as file, n.display as name, n.project, i.incl_ns
from include_nodes i
join file_names n on n.file = i.file
where i.run = cast($run as int)
order by i.node;

-- name: pass_tree
-- GCC's pass pipeline: each pass with the one it is in, named as it is shown
-- (a name that comes again under one parent with its occurrence).
select cast(pass as varchar) as pass, cast(parent as varchar) as parent,
       name || case when occurrence > 1 then ' #' || cast(occurrence as varchar) else '' end as name
from pass_nodes;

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

-- name: function_passes
-- The passes' time on a function ($function) in one run ($run), or in all ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int))
select cast(f.pass as varchar) as pass, sum(f.ns) as ns
from function_passes f join picked s on s.run = f.run
where f.function = cast($function as bigint)
group by f.pass;

-- name: header
-- A header ($file): what is of it alone over the runs (see headers), the
-- part of it reading it, the files its includes lead to, and its size.
with reading as (
  select sum(i.own_ns) as ns
  from include_nodes i join scope_runs s on s.run = i.run
  where i.file = cast($file as bigint)
),
leads as (
  select count(distinct r.below) as files
  from include_reach r join scope_runs s on s.run = r.run
  where r.file = cast($file as bigint) and r.below <> r.file
)
select cast(h.file as varchar) as file, h.path, sp.spelled, h.front_ns, h.est_ns, h.est_samples, h.passes_ns, h.units,
       coalesce((select ns from reading), 0) as reading_ns, (select files from leads) as files, h.bytes,
       (select count(*) from scope_runs) as all_units
from header_cost h
left join file_spelled sp on sp.file = h.file
where h.file = cast($file as bigint);

-- name: header_units
-- What of a header ($file) alone each run took: reading it, the rest of the
-- front end for it, and optimizing its functions.
with own as (
  select i.run, sum(i.own_ns) as front_ns, cast(0 as bigint) as back_ns
  from include_nodes i join scope_runs s on s.run = i.run
  where i.file = cast($file as bigint)
  group by i.run
  union all
  select t.run, t.front_ns, t.passes_ns
  from file_itself t join scope_runs s on s.run = t.run
  where t.file = cast($file as bigint)
)
select cast(o.run as varchar) as run, n.name, sum(o.front_ns) as front_ns, sum(o.back_ns) as back_ns
from own o join run_names n on n.run = o.run
group by o.run, n.name;

-- name: function
-- A function ($function): where it is defined, its template, and over the
-- report's runs its body in the front end, its optimization and its code.
with rows as (
  select f.* from run_functions f join scope_runs s on s.run = f.run
  where f.function = cast($function as bigint)
)
select cast(d.function as varchar) as function, d.name, cast(d.file as varchar) as file, n.display as path, d.line,
       d.declared_inline, cast(t.template as varchar) as template, t.name as template_name, t.is_template,
       (select coalesce(sum(case when body_kind <> 'template' then body_ns end), 0) from rows) as body_ns,
       (select count(distinct case when body_ns > 0 and body_kind <> 'template' then run end) from rows) as body_units,
       (select coalesce(sum(passes_ns), 0) from rows) as passes_ns,
       (select count(distinct case when passes_ns > 0 then run end) from rows) as passes_units,
       (select coalesce(sum(main_ns), 0) from rows) as main_ns,
       (select coalesce(sum(insns), 0) from rows) as insns,
       (select count(distinct case when insns > 0 then run end) from rows) as code_units,
       (select coalesce(sum(inlined_copies), 0) from rows) as inlined_copies,
       (select coalesce(sum(inlined_insns), 0) from rows) as inlined_insns,
       (select count(distinct case when inlined_copies > 0 then run end) from rows) as inlined_units,
       (select count(distinct run) from rows) as units,
       (select count(*) from scope_runs) as all_units
from functions d
left join templates t on t.template = d.template
left join file_names n on n.file = d.file
where d.function = cast($function as bigint);

-- name: function_units
-- What each run took for a function ($function): its body and optimizing it.
select cast(f.run as varchar) as run, n.name,
       sum(case when f.body_kind <> 'template' then coalesce(f.body_ns, 0) else 0 end) as front_ns,
       sum(f.passes_ns) as back_ns
from run_functions f
join scope_runs s on s.run = f.run
join run_names n on n.run = f.run
where f.function = cast($function as bigint)
group by f.run, n.name;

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

-- name: function_origins
-- Where in each run what needs a function ($function) first starts, as GCC's
-- "required from here" tells: the place, and what the run took for it.
select cast(q.place_file as varchar) as file, n.display as path, q.place_line as line, t.text, d.name as function,
       cast(f.run as varchar) as run, rn.name as run_name,
       sum(case when f.body_kind <> 'template' then coalesce(f.body_ns, 0) else 0 end + f.passes_ns) as ns
from run_functions f
join scope_runs s on s.run = f.run
join request_nodes q on q.run = f.run and q.node = f.request_node
join run_names rn on rn.run = f.run
left join file_names n on n.file = q.place_file
left join source_lines t on t.file = q.place_file and t.line = q.place_line
left join functions d on d.function = q.place_function
where f.function = cast($function as bigint)
group by q.place_file, n.display, q.place_line, t.text, d.name, f.run, rn.name;

-- name: function_inlined
-- What inlining left over the runs of other functions in a function
-- ($function, way 'into' it) or of it in others (way 'from').
select cast(case when $way = 'into' then i.from_function else i.into_function end as varchar) as function, d.name,
       sum(i.insns) as insns, sum(i.copies) as copies, count(distinct i.run) as units
from inlinings i
join scope_runs s on s.run = i.run
join functions d on d.function = case when $way = 'into' then i.from_function else i.into_function end
where case when $way = 'into' then i.into_function else i.from_function end = cast($function as bigint)
group by 1, d.name;

-- name: template
-- A template ($template): what it is (by its instances: 'function',
-- 'class', 'variable', or 'match' when it is only matched), where, and over
-- the report's runs its instances' time (see templates).
with kinds as (
  select kind, count(*) as n from instances
  where template = cast($template as bigint)
  group by kind
)
select cast(t.template as varchar) as template, t.name, cast(f.file as varchar) as file, t.file as path,
       (select min(i.line) from instances i where i.template = t.template and i.file = f.file) as line,
       coalesce((select kind from kinds where kind <> 'match' order by n desc, kind limit 1), 'match') as kind,
       t.own_est_ns, t.est_ns, t.samples, t.passes_ns, t.units, t.instances,
       (select count(*) from scope_runs) as all_units
from template_cost t
left join file_names f on f.display = t.file
where t.template = cast($template as bigint);

-- name: template_instances
-- A template's ($template) instances over the runs: the front end's time
-- processing each, without what it requests (estimated from samples), and
-- optimizing it, with the function it is where it is one.
with nodes as (
  select q.run, q.node, q.instance, q.est_ns, q.samples
  from request_nodes q
  join scope_runs s on s.run = q.run
  join instances i on i.instance = q.instance
  where i.template = cast($template as bigint)
),
optimized as (
  select n.instance, min(f.function) as function, sum(f.passes_ns) as back_ns
  from nodes n join run_functions f on f.run = n.run and f.request_node = n.node
  group by n.instance
)
select cast(n.instance as varchar) as instance, i.kind, i.name, i.arguments, cast(o.function as varchar) as function,
       sum(n.est_ns) as front_ns, sum(n.samples) as samples, coalesce(min(o.back_ns), 0) as back_ns,
       count(distinct n.run) as units
from nodes n
join instances i on i.instance = n.instance
left join optimized o on o.instance = n.instance
group by n.instance, i.kind, i.name, i.arguments, o.function;

-- name: template_origins
-- Where in each run what needs a template's ($template) instances that are
-- functions first starts: the place, the instance, and what the run took
-- for it (its body and optimizing it).
select cast(q.place_file as varchar) as file, n.display as path, q.place_line as line, t.text, pf.name as place_function,
       cast(f.function as varchar) as function, d.name, cast(f.run as varchar) as run, rn.name as run_name,
       sum(case when f.body_kind <> 'template' then coalesce(f.body_ns, 0) else 0 end + f.passes_ns) as ns
from run_functions f
join scope_runs s on s.run = f.run
join functions d on d.function = f.function
join request_nodes q on q.run = f.run and q.node = f.request_node
join run_names rn on rn.run = f.run
left join file_names n on n.file = q.place_file
left join source_lines t on t.file = q.place_file and t.line = q.place_line
left join functions pf on pf.function = q.place_function
where d.template = cast($template as bigint)
group by q.place_file, n.display, q.place_line, t.text, pf.name, f.function, d.name, f.run, rn.name;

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

-- name: template_code
-- What a template's ($template) instances that are functions were compiled
-- to, each over the runs, and what inlining copied of them into others.
select cast(f.function as varchar) as function, d.name, sum(f.insns) as insns,
       count(distinct case when f.insns > 0 then f.run end) as units,
       sum(f.inlined_copies) as copies, sum(f.inlined_insns) as inlined_insns
from run_functions f
join scope_runs s on s.run = f.run
join functions d on d.function = f.function
where d.template = cast($template as bigint)
group by f.function, d.name
having sum(f.insns) + sum(f.inlined_insns) > 0;

-- name: template_inlined
-- What inlining left in a template's ($template) instances, by the template
-- (or function) the inlined ones are of.
select cast(t.template as varchar) as template, t.name, t.is_template, sum(i.insns) as insns, sum(i.copies) as copies,
       count(distinct i.from_function) as functions, min(cast(i.from_function as varchar)) as function
from inlinings i
join scope_runs s on s.run = i.run
join functions d on d.function = i.into_function
join functions g on g.function = i.from_function
join templates t on t.template = g.template
where d.template = cast($template as bigint)
group by t.template, t.name, t.is_template;

-- name: request_line
-- A line ($file, $line) that requests instances: as request_lines has it.
with lines as (
  select c.file, c.line,
         sum(case when c.phase = 'front' then c.ns else 0 end) as front_ns,
         sum(case when c.phase = 'back' then c.ns else 0 end) as back_ns,
         sum(c.est_ns) as est_ns, sum(c.samples) as samples, count(distinct c.run) as units,
         min(c.function) as function
  from caused c
  where c.part = 'request' and c.file = cast($file as bigint) and c.line = cast($line as int)
  group by c.file, c.line
)
select cast(l.file as varchar) as file, n.display as path, n.project, l.line, t.text, d.name as function,
       l.front_ns, l.back_ns, l.est_ns, l.samples, l.units, (select count(*) from scope_runs) as all_units
from lines l
join file_names n on n.file = l.file
left join source_lines t on t.file = l.file and t.line = l.line
left join functions d on d.function = l.function;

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

-- name: pass_units
-- A pass ($pass) in each run: its time with the passes nested in it
-- (without garbage collection), and how many times it ran.
select cast(r.run as varchar) as run, n.name, sum(r.self_ns) as front_ns, cast(0 as bigint) as back_ns,
       sum(case when r.pass = cast($pass as bigint) then r.count else 0 end) as runs
from run_passes r
join scope_runs s on s.run = r.run
join pass_closure c on c.pass = r.pass
join run_names n on n.run = r.run
where c.ancestor = cast($pass as bigint)
group by r.run, n.name;

-- name: pass_functions
-- The functions a pass ($pass) and those nested in it spent time on, in one
-- run ($run) or all (''): the 200 largest, and the rest as one row (no
-- function, its name telling how many).
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
each as (
  select f.function, sum(f.ns) as ns
  from function_passes f
  join picked s on s.run = f.run
  join pass_closure c on c.pass = f.pass
  where c.ancestor = cast($pass as bigint)
  group by f.function
),
ranked as (
  select function, ns, row_number() over (order by ns desc, function) as k from each
)
select cast(r.function as varchar) as function, d.name, r.ns
from ranked r join functions d on d.function = r.function
where r.k <= 200
union all
select cast(null as varchar), cast(count(*) as varchar) || ' other functions', sum(ns)
from ranked where k > 200
having count(*) > 0;

-- name: pass_nested
-- The passes nested in a pass ($pass), itself too: each one's own time, in
-- one run ($run) or all ('').
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int))
select cast(r.pass as varchar) as pass, sum(r.self_ns) as ns
from run_passes r
join picked s on s.run = r.run
join pass_closure c on c.pass = r.pass
where c.ancestor = cast($pass as bigint)
group by r.pass;

-- name: source
-- A file ($file) as the source page shows it: its path, whether the session
-- keeps what is in it, and its own time as the Headers list has it where it
-- is a header.
select cast(f.file as varchar) as file, n.display as path, n.project, f.kept,
       h.file is not null as header, h.front_ns + h.passes_ns as own_ns, h.est_ns, h.est_samples
from files f
join file_names n on n.file = f.file
left join header_cost h on h.file = f.file
where f.file = cast($file as bigint);

-- name: source_text
-- What is in a file ($file), line by line, as the build read it.
select line, text from source_lines where file = cast($file as bigint) order by line;

-- name: source_units
-- The report's runs that read a file ($file): its source or by #include.
select cast(r.run as varchar) as run, n.name
from runs r
join scope_runs s on s.run = r.run
join run_names n on n.run = r.run
where r.source = cast($file as bigint)
   or r.run in (select run from include_nodes where file = cast($file as bigint))
order by n.name;

-- name: source_parts
-- What a file's ($file) lines took, in one run ($run) or all (''): the
-- bodies of the functions defined in it and their optimization, of those
-- its lines request too ('body', from line to end_line, by where they
-- start), what lines request ('requests', with the instances requested
-- first), what it declares and reading it ('declarations', 'reading', no
-- line).
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
here as (
  select c.* from caused c join picked k on k.run = c.run where c.file = cast($file as bigint)
),
firsts as (
  select q.place_line as line, count(distinct q.instance) as instances
  from request_nodes q
  join picked k on k.run = q.run
  join request_nodes p on p.run = q.run and p.node = q.parent
  where q.place_file = cast($file as bigint) and q.on_instance and not p.on_instance
  group by q.place_line
)
select 'body' as part, f.line, max(f.end_line) as end_line,
       cast(coalesce(min(case when f.placed_itself then f.function end), min(f.function)) as varchar) as function,
       coalesce(min(case when f.placed_itself then d.name end), min(d.name)) as name,
       sum(case when r.requests then coalesce(f.body_ns, 0) else 0 end) as front_ns, sum(f.passes_ns) as back_ns,
       cast(0 as bigint) as est_ns, cast(0 as bigint) as samples, cast(0 as bigint) as instances
from run_functions f
join picked k on k.run = f.run
join runs r on r.run = f.run
join functions d on d.function = f.function
where f.file = cast($file as bigint) and f.placed_file = cast($file as bigint)
group by f.line
union all
select 'requests', h.line, cast(null as int), cast(null as varchar), cast(null as varchar),
       sum(case when h.phase = 'front' then h.ns else 0 end), sum(case when h.phase = 'back' then h.ns else 0 end),
       sum(h.est_ns), sum(h.samples), coalesce(min(f.instances), 0)
from here h left join firsts f on f.line = h.line
where h.part = 'request' and h.line is not null
group by h.line
union all
select 'declarations', cast(null as int), cast(null as int), cast(null as varchar), cast(null as varchar),
       sum(h.ns), cast(0 as bigint), sum(h.est_ns), sum(h.samples), cast(0 as bigint)
from here h where h.part = 'declarations'
union all
select 'reading', cast(null as int), cast(null as int), cast(null as varchar), cast(null as varchar),
       sum(i.own_ns), cast(0 as bigint), cast(0 as bigint), cast(0 as bigint), cast(0 as bigint)
from include_nodes i join picked k on k.run = i.run where i.file = cast($file as bigint);

-- name: source_includes
-- A file's ($file) #include lines, in one run ($run) or all (''): the file
-- each names, how the project includes it, whether its source is kept, and
-- the runs that read it there and that read nothing there (it was read
-- before).
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
each as (
  select d.run, d.line, d.to_file, bool_or(d.read) as read
  from include_directives d join picked k on k.run = d.run
  where d.from_file = cast($file as bigint)
  group by d.run, d.line, d.to_file
)
select e.line, cast(e.to_file as varchar) as file, coalesce(sp.spelled, n.display, '?') as name,
       coalesce(f.kept = 'kept', false) as kept,
       count(distinct case when e.read then e.run end) as read,
       count(distinct case when not e.read then e.run end) as skipped
from each e
left join file_names n on n.file = e.to_file
left join files f on f.file = e.to_file
left join file_spelled sp on sp.file = e.to_file
group by e.line, e.to_file, sp.spelled, n.display, f.kept;

-- name: source_includers
-- The #include lines of other files that name a file ($file), in one run
-- ($run) or all (''): where, and the runs that read it there and that read
-- nothing there.
with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int)),
each as (
  select d.run, d.from_file, d.line, bool_or(d.read) as read
  from include_directives d join picked k on k.run = d.run
  where d.to_file = cast($file as bigint)
  group by d.run, d.from_file, d.line
)
select cast(e.from_file as varchar) as file, n.display as path, coalesce(f.kept = 'kept', false) as kept, e.line,
       count(distinct case when e.read then e.run end) as read,
       count(distinct case when not e.read then e.run end) as skipped
from each e
join file_names n on n.file = e.from_file
left join files f on f.file = e.from_file
group by e.from_file, n.display, f.kept, e.line;

-- name: list_sizes
-- How many rows each list has: a report that keeps the largest tells of how
-- many.
select 'functions' as list, count(*) as n from function_cost
union all select 'templates', count(*) from template_cost
union all select 'headers', count(*) from header_cost
union all select 'request_lines', count(*) from (
  select distinct c.file, c.line from caused c where c.part = 'request' and c.line is not null
) l
union all select 'passes', count(*) from (
  select distinct r.pass from run_passes r join scope_runs s on s.run = r.run
) p;
