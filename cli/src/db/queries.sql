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
select phase, ns from phase_cost order by phase_order;

-- name: timevars
select name, wall_ns, ggc_bytes from timevar_cost order by wall_ns desc, name;

-- name: compile_parts
-- What of the compile time no file of the source is the cause of, by phase
-- ('front', 'back'): reading files (preprocessing, of the project's files and
-- the others), garbage collection, gnumonic's own, what samples do not divide,
-- and passes on whole units.
with read as (
  select i.run, i.file, i.own_ns
  from include_nodes i join scope_runs s on s.run = i.run
),
phases as (
  select p.run, case when p.phase = 'frontend' then 'front' else 'back' end as phase, p.gc_ns, p.own_ns
  from run_phases p join scope_runs s on s.run = p.run
  where p.phase in ('frontend', 'lowering', 'ipa', 'late_ipa', 'optimize_codegen')
),
whole as (
  select p.run, p.self_ns - coalesce(f.ns, 0) as ns
  from run_passes p
  join scope_runs s on s.run = p.run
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
from runs r join scope_runs s on s.run = r.run
union all
select 'back', 'passes on whole units', sum(ns), count(distinct run) from whole where ns > 0;

-- name: caused_files
-- What each file of the source is the cause of in a phase ($phase: 'front' or
-- 'back'): see the view caused.
select cast(c.file as varchar) as file, n.display as name, n.project, f.path = '?' as nowhere,
       sum(c.ns) as ns, sum(c.est_ns) as est_ns, sum(c.samples) as samples,
       count(distinct c.run) as units
from caused c
join file_names n on n.file = c.file
join files f on f.file = c.file
where c.phase = $phase
group by c.file, n.display, n.project, f.path;

-- name: caused_in_file
-- What a file ($file) is the cause of in a phase ($phase), by function and
-- line: a function's own ('itself'), what a line in it requests ('request',
-- function null outside of functions), and what it declares; with the text
-- of the line.
with here as (
  select c.part, c.function, c.line, sum(c.ns) as ns, sum(c.est_ns) as est_ns, sum(c.samples) as samples,
         count(distinct c.run) as units
  from caused c
  where c.phase = $phase and c.file = cast($file as bigint)
  group by c.part, c.function, c.line
),
functions_here as (
  select c.function, count(distinct c.run) as units
  from caused c
  where c.phase = $phase and c.file = cast($file as bigint) and c.function is not null
  group by c.function
)
select h.part, cast(h.function as varchar) as function, d.name as function_name, d.line as function_line,
       coalesce(u.units, 0) as function_units, h.line, l.text, h.ns, h.est_ns, h.samples, h.units
from here h
left join functions d on d.function = h.function
left join functions_here u on u.function = h.function
left join source_lines l on l.file = cast($file as bigint) and l.line = h.line;

-- name: caused_at
-- What a line ($file, $line) requests, over the runs, by the way to it
-- (path; parent, the way above, null at the line): each one's own time in a
-- phase ($phase), and the runs that took it.
with nodes as (
  select q.run, q.node, q.path_id, q.parent, q.what, q.instance
  from request_nodes q join scope_runs s on s.run = q.run
  where q.place_file = cast($file as bigint) and q.place_line = cast($line as int) and q.on_instance
),
own as (
  select c.path, sum(c.ns) as ns, sum(c.est_ns) as est_ns, sum(c.samples) as samples
  from caused c
  where c.phase = $phase and c.file = cast($file as bigint) and c.line = cast($line as int) and c.path is not null
  group by c.path
),
ways as (
  select n.path_id, min(p.path_id) as parent, min(n.what) as what, min(n.instance) as instance,
         count(distinct n.run) as units
  from nodes n
  left join request_nodes p on p.run = n.run and p.node = n.parent and p.on_instance
  group by n.path_id
)
select cast(w.path_id as varchar) as path, cast(w.parent as varchar) as parent, w.what,
       i.kind, i.name, i.arguments, cast(i.template as varchar) as template,
       coalesce(o.ns, 0) as ns, coalesce(o.est_ns, 0) as est_ns, coalesce(o.samples, 0) as samples, w.units
from ways w
left join own o on o.path = w.path_id
left join instances i on i.instance = w.instance;
