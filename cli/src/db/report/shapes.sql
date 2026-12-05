-- SPDX-License-Identifier: Apache-2.0
--
-- What gnumonic shapes what the pages show from, by name: the lists
-- (db/lists.rs), the trees of compile time and of requests (db/flame.rs),
-- the include map (db/includes.rs). Not asked by the pages themselves.
-- Parameters as in queries.sql.

-- name: phases
-- Of one unit ($unit), or of all the report's ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit)
select p.phase, min(p.phase_order) as phase_order, sum(p.ns) as ns
from unit_phases p join picked s on s.unit = p.unit
group by p.phase
order by phase_order;

-- name: compile_parts
-- What of the compile time no file of the source is the cause of, by phase
-- ('parse', 'optimization'): reading files (preprocessing, of the project's files and
-- the others), garbage collection, gnumonic's own, what samples do not divide,
-- and passes on whole units.
-- Of one unit ($unit), or of all the report's ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit),
read as (
  select i.unit, i.file, i.self_ns
  from include_nodes i join picked s on s.unit = i.unit
),
phases as (
  select p.unit, case when g.stage = 'frontend' then 'parse' else 'optimization' end as phase, p.gc_ns, p.overhead_ns
  from unit_phases p join picked s on s.unit = p.unit
  join phase_stages g on g.phase = p.phase
),
whole as (
  select p.unit, p.self_ns - coalesce(f.ns, 0) as ns
  from unit_passes p
  join picked s on s.unit = p.unit
  left join (select unit, pass, sum(ns) as ns from function_passes group by unit, pass) f
    on f.unit = p.unit and f.pass = p.pass
)
select 'parse' as phase, case when n.project then 'project headers' else 'headers from outside' end as part,
       sum(r.self_ns) as ns, count(distinct r.unit) as units
from read r join report.file_names n on n.file = r.file
group by 1, 2
union all
select phase, 'garbage collection', sum(gc_ns), count(distinct case when gc_ns > 0 then unit end) from phases group by phase
union all
select phase, 'gnumonic', sum(overhead_ns), count(distinct case when overhead_ns > 0 then unit end) from phases group by phase
union all
select 'parse', 'not divided', sum(r.undivided_ns), count(distinct case when r.undivided_ns > 0 then r.unit end)
from units r join picked s on s.unit = r.unit
union all
select 'optimization', 'passes on whole units', sum(ns), count(distinct unit) from whole where ns > 0
order by 1, 2;

-- name: caused_files
-- What each file of the source is the cause of in a phase ($phase: 'parse'
-- or 'passes'): see the view caused.
-- Of one unit ($unit), or of all the report's ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit),
-- By unit first: the units are then counted, not told apart.
by_run as (
  select c.file, c.unit, sum(c.ns) as ns, sum(c.est_ns) as est_ns, sum(c.samples) as samples
  from caused c join picked k on k.unit = c.unit
  where c.phase = $phase
  group by c.file, c.unit
),
by_file as (
  select file, sum(ns) as ns, sum(est_ns) as est_ns, sum(samples) as samples, count(*) as units
  from by_run group by file
)
select cast(c.file as varchar) as file, coalesce(sp.spelled, n.display, '?') as name, coalesce(n.project, false) as project,
       coalesce(f.path, '?') = '?' as nowhere, c.ns, c.est_ns, c.samples, c.units
from by_file c
left join report.file_names n on n.file = c.file
left join files f on f.file = c.file
left join report.file_spelled sp on sp.file = c.file
order by 1;

-- name: whole_passes
-- The passes' time on whole units, not on one function: of a pass, its own
-- time but what it took on functions. Of one unit ($unit), or of all ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit),
on_functions as (
  select f.unit, f.pass, sum(f.ns) as ns
  from function_passes f join picked s on s.unit = f.unit
  group by f.unit, f.pass
)
select cast(p.pass as varchar) as pass, sum(p.self_ns - coalesce(f.ns, 0)) as ns
from unit_passes p
join picked s on s.unit = p.unit
left join on_functions f on f.unit = p.unit and f.pass = p.pass
group by p.pass
having sum(p.self_ns - coalesce(f.ns, 0)) > 0
order by 1;

-- name: include_tree
-- What a unit ($unit) read by #include, in the order it read them: each read
-- of a file below the one whose directive read it, with what it includes.
select i.node, i.parent, cast(i.file as varchar) as file, n.display as name, n.project, i.incl_ns
from include_nodes i
join report.file_names n on n.file = i.file
where i.unit = $unit
order by i.node;

-- name: include_edges
-- The includes the project's files have (see the view include_edges), and
-- whether the file included is of the project.
-- Of one unit ($unit), or of all the report's ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit)
select e.edge, cast(e.from_file as varchar) as from_file, cast(e.to_file as varchar) as to_file,
       n.project as to_project
from report.include_edges e join report.file_names n on n.file = e.to_file
where e.edge in (
  select e.edge from include_directives d
  join picked s on s.unit = d.unit
  join report.include_edges e on e.from_file = d.from_file and e.to_file = d.to_file
)
order by e.edge;

-- name: include_edge_units
-- In which units each include is, and whether there it read the file.
-- Of one unit ($unit), or of all the report's ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit)
select d.unit, e.edge, bool_or(d.read) as read
from include_directives d
join picked s on s.unit = d.unit
join report.include_edges e on e.from_file = d.from_file and e.to_file = d.to_file
group by d.unit, e.edge
order by 1, 2;

-- name: include_files
-- The files of the include map: their names, a file from outside as the
-- project includes it most (<vector>), and their time. Of a source, its units'
-- (without garbage collection and gnumonic's own); of a header, preprocessing
-- and parsing it (but the instances its lines request) and optimizing its
-- functions, itself (own) and with what is below it (value). preprocess* and
-- optimization* are those phases' parts.
-- Of one unit ($unit), or of all the report's ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit),
map as (
  select e.from_file as file from report.include_edges e join include_directives d on d.from_file = e.from_file and d.to_file = e.to_file join picked s on s.unit = d.unit
  union
  select e.to_file from report.include_edges e join include_directives d on d.from_file = e.from_file and d.to_file = e.to_file join picked s on s.unit = d.unit
),
own as (
  select unit, file, sum(read_ns) as read_ns, sum(parse_ns) as parse_ns, sum(passes_ns) as passes_ns from (
    select i.unit, i.file, i.self_ns as read_ns, 0 as parse_ns, 0 as passes_ns from include_nodes i join picked s on s.unit = i.unit
    union all
    select t.unit, t.file, 0, t.parse_ns, t.passes_ns from file_itself t join picked s on s.unit = t.unit
  ) x group by unit, file
),
itself as (
  select file, sum(read_ns) as read_ns, sum(parse_ns) as parse_ns, sum(passes_ns) as passes_ns from own group by file
),
below as (
  select r.file, sum(o.read_ns) as read_ns, sum(o.parse_ns) as parse_ns, sum(o.passes_ns) as passes_ns
  from include_reach r
  join own o on o.unit = r.unit and o.file = r.below
  where r.file in (select file from map) and r.unit in (select unit from picked)
  group by r.file
),
units_of as (
  select r.source as file,
         sum(p.ns - p.gc_ns - p.overhead_ns) as ns,
         sum(case when g.stage = 'optimization' then p.ns - p.gc_ns - p.overhead_ns else 0 end) as optimization_ns,
         count(distinct r.unit) as units
  from units r join picked s on s.unit = r.unit join unit_phases p on p.unit = r.unit
  left join phase_stages g on g.phase = p.phase
  where r.source is not null
  group by r.source
),
read_of as (
  select r.source as file, sum(c.preprocess_ns) as preprocess_ns
  from units r join picked s on s.unit = r.unit join unit_cost c on c.unit = r.unit
  where r.source is not null
  group by r.source
)
select cast(m.file as varchar) as file, n.display as name,
       sp.spelled,
       u.file is not null as source,
       coalesce(u.ns, b.read_ns + b.parse_ns + b.passes_ns, 0) as value,
       coalesce(u.ns, i.read_ns + i.parse_ns + i.passes_ns, 0) as own,
       case when u.file is not null then coalesce(d.preprocess_ns, 0) else coalesce(b.read_ns, 0) end as preprocess,
       case when u.file is not null then coalesce(d.preprocess_ns, 0) else coalesce(i.read_ns, 0) end as preprocess_own,
       coalesce(u.optimization_ns, b.passes_ns, 0) as optimization,
       coalesce(u.optimization_ns, i.passes_ns, 0) as optimization_own
from map m
join report.file_names n on n.file = m.file
left join units_of u on u.file = m.file
left join read_of d on d.file = m.file
left join itself i on i.file = m.file
left join below b on b.file = m.file
left join report.file_spelled sp on sp.file = m.file
order by 1;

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
join report.file_names n on n.file = f.file
cross join scope_settings c
order by 1;

-- name: functions
-- Functions by their time: parsing their bodies and optimizing
-- them, summed over units; and the code they were compiled to.
with code as (
  select f.function, sum(f.insns) as insns, count(distinct case when f.insns > 0 then f.unit end) as code_units,
         sum(f.inlined_insns) as inlined_insns, sum(f.inlined_copies) as inlined_copies,
         count(distinct case when f.inlined_copies > 0 then f.unit end) as inlined_units
  from unit_functions f join scope_units s on s.unit = f.unit
  group by f.function
)
select cast(c.function as varchar) as function, c.name, cast(c.file as varchar) as file,
       c.parse_ns, c.passes_ns, c.units,
       coalesce(k.insns, 0) as insns, coalesce(k.code_units, 0) as code_units,
       coalesce(k.inlined_insns, 0) as inlined_insns, coalesce(k.inlined_copies, 0) as inlined_copies,
       coalesce(k.inlined_units, 0) as inlined_units
from function_cost c left join code k on k.function = c.function
order by 1;

-- name: templates
-- Templates by parsing their instances (estimated from
-- samples, without the instances they request) and optimizing those that are
-- functions; est_ns and samples are with what they request.
select cast(t.template as varchar) as template, t.name, cast(t.file as varchar) as file,
       t.self_est_ns, t.incl_est_ns, t.samples, t.passes_ns, t.units, t.instances
from template_cost t
order by 1;

-- name: headers
-- Headers by what is of them alone, over the units: preprocessing and
-- parsing (reading
-- them, their functions' bodies, what they declare; est_ns of it estimated)
-- and optimizing their functions; one from outside also as the project
-- includes it (<vector>).
select cast(h.file as varchar) as file, n.display as path, sp.spelled, h.preprocess_ns, h.parse_ns,
       h.est_ns, h.samples, h.passes_ns, h.units
from header_cost h
join report.file_names n on n.file = h.file
left join report.file_spelled sp on sp.file = h.file
order by 1;

-- name: request_lines
-- The lines that request instances of templates first, by what that brings
-- in over the units: the instances and all they request in turn, in the front
-- end (est_ns of it estimated) and optimizing them.
with lines as (
  select c.file, c.line,
         sum(case when c.phase = 'parse' then c.ns else 0 end) as parse_ns,
         sum(case when c.phase = 'passes' then c.ns else 0 end) as passes_ns,
         sum(c.est_ns) as est_ns, sum(c.samples) as samples, count(distinct c.unit) as units,
         min(c.function) as function
  from caused c
  where c.part = 'request' and c.line is not null
  group by c.file, c.line
)
select cast(l.file as varchar) as file, n.display as path, l.line, t.text, d.name as function,
       l.parse_ns, l.passes_ns, l.est_ns, l.samples, l.units
from lines l
join report.file_names n on n.file = l.file
left join source_lines t on t.file = l.file and t.line = l.line
left join functions d on d.function = l.function
order by 1, 3;

-- name: passes
-- Each pass of the pipeline that ran, over the units: alone, with the passes
-- nested in it, and how many times it ran; with the passes it is in, from
-- the pass list down.
with named as (
  select pass, name || case when occurrence > 1 then ' #' || cast(occurrence as varchar) else '' end as name, parent
  from pass_nodes
),
within as (
  select c.pass, string_agg(a.name, ' / ' order by c.distance desc) as within
  from pass_closure c join named a on a.pass = c.ancestor
  where c.distance > 0
  group by c.pass
)
select cast(c.pass as varchar) as pass, n.name, p.name as parent, w.within, c.self_ns, c.incl_ns, c.count
from pass_cost c
join named n on n.pass = c.pass
join named p on p.pass = c.parent
join within w on w.pass = c.pass
where c.units > 0 and (c.count > 0 or c.incl_ns > 0)
order by 1;

-- name: function_requests
-- What a function ($function) requests over the units: the instances its
-- lines request first, and, of an instance, those requested while it was;
-- each way (path) with the one above it (parent, null at the top), its own
-- time parsing (est_ns of it estimated) and optimizing.
with mine as (
  select f.unit, f.request_node as node
  from unit_functions f join scope_units s on s.unit = f.unit
  where f.function = $function and f.request_node is not null
),
nodes as (
  select q.unit, q.node, q.parent, q.path_id, q.instance, q.outside_est_ns, q.outside_samples,
         q.parent in (select m.node from mine m where m.unit = q.unit) as top
  from request_nodes q join request_closure c on c.unit = q.unit and c.node = q.node
  join mine m on m.unit = c.unit and m.node = c.ancestor
  where c.distance > 0
  union all
  select q.unit, q.node, q.parent, q.path_id, q.instance, q.outside_est_ns, q.outside_samples,
         not pp.on_instance as top
  from request_nodes q
  join request_places qp on qp.unit = q.unit and qp.node = q.node
  join request_places pp on pp.unit = q.unit and pp.node = q.parent
  where qp.place_function = $function and qp.on_instance
),
ways as (
  select n.path_id, min(case when n.top then null else p.path_id end) as parent, min(n.instance) as instance,
         sum(n.outside_est_ns + coalesce(b.parse_ns, 0)) as parse_ns, sum(n.outside_est_ns) as est_ns,
         sum(n.outside_samples) as samples, sum(coalesce(b.passes_ns, 0)) as passes_ns, count(distinct n.unit) as units
  from nodes n
  left join request_nodes p on p.unit = n.unit and p.node = n.parent
  left join report.node_bodies b on b.unit = n.unit and b.node = n.node
  group by n.path_id
)
select cast(w.path_id as varchar) as path, cast(w.parent as varchar) as parent, cast(w.instance as varchar) as instance,
       i.kind, i.name, i.arguments, cast(i.template as varchar) as template,
       w.parse_ns, w.est_ns, w.samples, w.passes_ns, w.units
from ways w left join instances i on i.instance = w.instance
order by 1;

-- name: template_requests
-- What a template's ($template) instances request over the units: below its
-- outermost instances in each unit (an instance of it in another of it is
-- that one's); as function_requests.
with mine as (
  select q.unit, q.node
  from request_nodes q
  join scope_units s on s.unit = q.unit
  join instances i on i.instance = q.instance
  where i.template = $template and q.fold_node = q.node
),
nodes as (
  select q.unit, q.node, q.parent, q.path_id, q.instance, q.outside_est_ns, q.outside_samples,
         q.parent in (select m.node from mine m where m.unit = q.unit) as top
  from request_nodes q join request_closure c on c.unit = q.unit and c.node = q.node
  join mine m on m.unit = c.unit and m.node = c.ancestor
  where c.distance > 0
),
ways as (
  select n.path_id, min(case when n.top then null else p.path_id end) as parent, min(n.instance) as instance,
         sum(n.outside_est_ns + coalesce(b.parse_ns, 0)) as parse_ns, sum(n.outside_est_ns) as est_ns,
         sum(n.outside_samples) as samples, sum(coalesce(b.passes_ns, 0)) as passes_ns, count(distinct n.unit) as units
  from nodes n
  left join request_nodes p on p.unit = n.unit and p.node = n.parent
  left join report.node_bodies b on b.unit = n.unit and b.node = n.node
  group by n.path_id
)
select cast(w.path_id as varchar) as path, cast(w.parent as varchar) as parent, cast(w.instance as varchar) as instance,
       i.kind, i.name, i.arguments, cast(i.template as varchar) as template,
       w.parse_ns, w.est_ns, w.samples, w.passes_ns, w.units
from ways w left join instances i on i.instance = w.instance
order by 1;

-- name: line_requests
-- What a line ($file, $line) requests over the units, by the way to it; as
-- function_requests.
with nodes as (
  select q.unit, q.node, q.parent, q.path_id, q.instance, q.outside_est_ns, q.outside_samples,
         not pp.on_instance as top
  from request_nodes q
  join request_places qp on qp.unit = q.unit and qp.node = q.node
  join request_places pp on pp.unit = q.unit and pp.node = q.parent
  where qp.place_file = $file and qp.place_line = $line and qp.on_instance
),
ways as (
  select n.path_id, min(case when n.top then null else p.path_id end) as parent, min(n.instance) as instance,
         sum(n.outside_est_ns + coalesce(b.parse_ns, 0)) as parse_ns, sum(n.outside_est_ns) as est_ns,
         sum(n.outside_samples) as samples, sum(coalesce(b.passes_ns, 0)) as passes_ns, count(distinct n.unit) as units
  from nodes n
  left join request_nodes p on p.unit = n.unit and p.node = n.parent
  left join report.node_bodies b on b.unit = n.unit and b.node = n.node
  group by n.path_id
)
select cast(w.path_id as varchar) as path, cast(w.parent as varchar) as parent, cast(w.instance as varchar) as instance,
       i.kind, i.name, i.arguments, cast(i.template as varchar) as template,
       w.parse_ns, w.est_ns, w.samples, w.passes_ns, w.units
from ways w left join instances i on i.instance = w.instance
order by 1;
