-- SPDX-License-Identifier: Apache-2.0
--
-- What the pages of the HTML report ask, by name (gnumonic serve:
-- /api/q/<name>). Parameters ($name) tell which unit, function... a page is
-- of. The lists, the trees and the include map are shaped by the server
-- from the queries of shapes.sql. Ids are text: they are 64-bit, more than
-- a JavaScript number holds.

-- name: build
-- The build as a whole, and what makes its measurements less than whole.
select t.*, h.*, b.wall_ns, b.finished, b.exit_code, b.exit_signal,
       b.cpus, b.ccache, b.busy_ns, b.max_parallelism, b.max_concurrent_rss_bytes,
       case when b.busy_ns = 0 then 0.0 else cast(b.units_wall_ns as double) / b.busy_ns end as average_parallelism,
       (select count(*) from unreadable_records) as unreadable_records,
       b.command, b.cwd, b.timevar_mode as timevars_mode,
       (select project_root from scope_settings) as project_root,
       (select count(*) from changed_files) as changed_files
from scope_totals t cross join data_health h cross join build b;

-- name: units
-- Every unit of the build, also those the report leaves out, when it ran,
-- with its preprocessing, parsing and optimization phases: for the build's
-- timeline. Compiles of a source are told apart
-- by their options.
with read as (
  select unit, sum(self_ns) as ns from include_nodes group by unit
),
parts as (
  select p.unit,
         sum(case when g.stage = 'frontend' then p.ns else 0 end) as frontend_ns,
         sum(case when g.stage = 'optimization' then p.ns else 0 end) as optimization_ns
  from unit_phases p left join phase_stages g on g.phase = p.phase
  group by p.unit
)
select cast(r.unit as varchar) as unit, n.name, cast(r.source as varchar) as source,
       f.display as source_name, array_to_string(r.options, ' ') as options, r.variant,
       r.start_ns, r.end_ns, r.end_ns - r.start_ns as wall_ns, r.share_ns, r.peak_rss_bytes, r.errors,
       r.unit in (select unit from scope_units) as in_report,
       coalesce(d.ns, 0) as preprocess_ns, coalesce(p.frontend_ns, 0) - coalesce(d.ns, 0) as parse_ns,
       coalesce(p.optimization_ns, 0) as optimization_ns
from units r
join report.unit_names n on n.unit = r.unit
left join report.file_names f on f.file = r.source
left join parts p on p.unit = r.unit
left join read d on d.unit = r.unit
order by r.start_ns, n.name;

-- name: timevars
-- Of one unit ($unit), or of all the report's ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit)
select ltrim(t.name, '|') as name, sum(t.incl_wall_ns) as wall_ns, sum(t.ggc_bytes) as ggc_bytes
from timevars t join picked s on s.unit = t.unit
where t.parent is null and t.name <> 'TOTAL' and not starts_with(t.name, 'phase ')
group by ltrim(t.name, '|')
order by wall_ns desc, name;

-- name: unit
-- One unit ($unit): what it compiled and how, with the other compiles of its
-- source in the report.
select cast(r.unit as varchar) as unit, n.name, cast(r.source as varchar) as source, f.display as source_name,
       r.variant, r.argv, r.start_ns, r.end_ns, r.share_ns, r.user_ns + r.sys_ns as cpu_ns, r.peak_rss_bytes,
       r.errors, r.unit in (select unit from scope_units) as in_report,
       (select count(*) from units o join scope_units s on s.unit = o.unit where o.source = r.source) as compiles
from units r
join report.unit_names n on n.unit = r.unit
left join report.file_names f on f.file = r.source
where r.unit = $unit;

-- name: pass_tree
-- GCC's pass pipeline: each pass with the one it is in, named as it is shown
-- (a name that comes again under one parent with its occurrence).
select cast(pass as varchar) as pass, cast(parent as varchar) as parent,
       name || case when occurrence > 1 then ' #' || cast(occurrence as varchar) else '' end as name
from pass_nodes
order by 1;

-- name: function_passes
-- The passes' time on a function ($function) in one unit ($unit), or in
-- all ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit)
select cast(f.pass as varchar) as pass, sum(f.ns) as ns
from function_passes f join picked s on s.unit = f.unit
where f.function = $function
group by f.pass
order by 1;

-- name: header
-- A header ($file): what is of it alone over the units (see headers), the
-- part of it reading it, the files its includes lead to, and its size.
with leads as (
  select count(distinct r.below) as files
  from include_reach r join scope_units s on s.unit = r.unit
  where r.file = $file and r.below <> r.file
)
select cast(h.file as varchar) as file, n.display as path, sp.spelled, h.preprocess_ns, h.parse_ns,
       h.est_ns, h.samples, h.passes_ns, h.units,
       (select files from leads) as files, h.bytes, (select count(*) from scope_units) as all_units
from header_cost h
join report.file_names n on n.file = h.file
left join report.file_spelled sp on sp.file = h.file
where h.file = $file;

-- name: header_units
-- What of a header ($file) alone each unit took: reading it, parsing it, and
-- optimizing its functions.
with own as (
  select i.unit, sum(i.self_ns) as preprocess_ns, cast(0 as bigint) as parse_ns, cast(0 as bigint) as passes_ns
  from include_nodes i join scope_units s on s.unit = i.unit
  where i.file = $file
  group by i.unit
  union all
  select t.unit, 0, t.parse_ns, t.passes_ns
  from file_itself t
  where t.file = $file
)
select cast(o.unit as varchar) as unit, n.name, sum(o.preprocess_ns) as preprocess_ns, sum(o.parse_ns) as parse_ns,
       sum(o.passes_ns) as passes_ns
from own o join report.unit_names n on n.unit = o.unit
group by o.unit, n.name
order by 1;

-- name: function
-- A function ($function): where it is defined, its template, and over the
-- report's units parsing its body, its optimization and its code.
with rows as (
  select f.* from unit_functions f join scope_units s on s.unit = f.unit
  where f.function = $function
)
select cast(d.function as varchar) as function, d.name, cast(d.file as varchar) as file, n.display as path, d.line,
       d.declared_inline, cast(t.template as varchar) as template, t.name as template_name, t.is_template,
       (select coalesce(sum(c.parse_ns), 0) from unit_function_cost c where c.function = d.function) as parse_ns,
       (select count(distinct c.unit) from unit_function_cost c where c.function = d.function and c.parse_ns > 0)
         as parse_units,
       (select coalesce(sum(passes_ns), 0) from rows) as passes_ns,
       (select count(distinct case when passes_ns > 0 then unit end) from rows) as passes_units,
       (select coalesce(sum(output_ns), 0) from rows) as output_ns,
       (select coalesce(sum(insns), 0) from rows) as insns,
       (select count(distinct case when insns > 0 then unit end) from rows) as code_units,
       (select coalesce(sum(inlined_copies), 0) from rows) as inlined_copies,
       (select coalesce(sum(inlined_insns), 0) from rows) as inlined_insns,
       (select count(distinct case when inlined_copies > 0 then unit end) from rows) as inlined_units,
       (select count(distinct unit) from rows) as units,
       (select count(*) from scope_units) as all_units
from functions d
left join templates t on t.template = d.template
left join report.file_names n on n.file = d.file
where d.function = $function;

-- name: function_units
-- What each unit took for a function ($function): its body and optimizing it.
select cast(c.unit as varchar) as unit, n.name, sum(c.parse_ns) as parse_ns, sum(c.passes_ns) as passes_ns
from unit_function_cost c
join report.unit_names n on n.unit = c.unit
where c.function = $function
group by c.unit, n.name
order by 1;

-- name: function_origins
-- Where in each unit what needs a function ($function) first starts, as GCC's
-- "required from here" tells: the place, and what the unit took for it.
select cast(q.place_file as varchar) as file, n.display as path, q.place_line as line, t.text, d.name as function,
       cast(f.unit as varchar) as unit, rn.name as unit_name,
       sum(c.own_ns) as ns
from unit_functions f
join unit_function_cost c on c.unit = f.unit and c.row = f.row
join report.request_places q on q.unit = f.unit and q.node = f.request_node
join report.unit_names rn on rn.unit = f.unit
left join report.file_names n on n.file = q.place_file
left join source_lines t on t.file = q.place_file and t.line = q.place_line
left join functions d on d.function = q.place_function
where f.function = $function
group by q.place_file, n.display, q.place_line, t.text, d.name, f.unit, rn.name
order by 1, 3, 5, 6;

-- name: function_inlined
-- What inlining left over the units of other functions in a function
-- ($function, way 'into' it) or of it in others (way 'from').
select cast(case when $way = 'into' then i.from_function else i.into_function end as varchar) as function, d.name,
       sum(i.insns) as insns, sum(i.copies) as copies, count(distinct i.unit) as units
from inlinings i
join scope_units s on s.unit = i.unit
join functions d on d.function = case when $way = 'into' then i.from_function else i.into_function end
where case when $way = 'into' then i.into_function else i.from_function end = $function
group by 1, d.name
order by 1;

-- name: template
-- A template ($template): what it is (by its instances: 'function',
-- 'class', 'variable', or 'match' when it is only matched), where, and over
-- the report's units its instances' time (see templates).
with kinds as (
  select kind, count(*) as n from instances
  where template = $template
  group by kind
)
select cast(t.template as varchar) as template, t.name, cast(t.file as varchar) as file, f.display as path,
       (select min(i.line) from instances i where i.template = t.template and i.file = t.file) as line,
       coalesce((select kind from kinds where kind <> 'match' order by n desc, kind limit 1), 'match') as kind,
       t.self_est_ns, t.incl_est_ns, t.samples, t.passes_ns, t.units, t.instances,
       (select count(*) from scope_units) as all_units
from template_cost t
left join report.file_names f on f.file = t.file
where t.template = $template;

-- name: template_instances
-- A template's ($template) instances over the units: parsing each, without
-- what it requests (estimated from samples), and optimizing it, with the
-- function it is where it is one.
with nodes as (
  select q.unit, q.node, q.instance, q.est_ns, q.samples
  from request_nodes q
  join instances i on i.instance = q.instance
  where i.template = $template
),
optimized as (
  select n.instance, min(f.function) as function, sum(f.passes_ns) as passes_ns
  from nodes n join unit_functions f on f.unit = n.unit and f.request_node = n.node
  group by n.instance
)
select cast(n.instance as varchar) as instance, i.kind, i.name, i.arguments, cast(o.function as varchar) as function,
       sum(n.est_ns) as parse_ns, sum(n.samples) as samples, coalesce(min(o.passes_ns), 0) as passes_ns,
       count(distinct n.unit) as units
from nodes n
join instances i on i.instance = n.instance
left join optimized o on o.instance = n.instance
group by n.instance, i.kind, i.name, i.arguments, o.function
order by 1, 5;

-- name: template_origins
-- Where in each unit what needs a template's ($template) instances that are
-- functions first starts: the place, the instance, and what the unit took
-- for it (its body and optimizing it).
select cast(q.place_file as varchar) as file, n.display as path, q.place_line as line, t.text, pf.name as place_function,
       cast(f.function as varchar) as function, d.name, cast(f.unit as varchar) as unit, rn.name as unit_name,
       sum(c.own_ns) as ns
from unit_functions f
join unit_function_cost c on c.unit = f.unit and c.row = f.row
join functions d on d.function = f.function
join report.request_places q on q.unit = f.unit and q.node = f.request_node
join report.unit_names rn on rn.unit = f.unit
left join report.file_names n on n.file = q.place_file
left join source_lines t on t.file = q.place_file and t.line = q.place_line
left join functions pf on pf.function = q.place_function
where d.template = $template
group by q.place_file, n.display, q.place_line, t.text, pf.name, f.function, d.name, f.unit, rn.name
order by 1, 3, 6, 8;

-- name: template_code
-- What a template's ($template) instances that are functions were compiled
-- to, each over the units, and what inlining copied of them into others.
select cast(f.function as varchar) as function, d.name, sum(f.insns) as insns,
       count(distinct case when f.insns > 0 then f.unit end) as units,
       sum(f.inlined_copies) as copies, sum(f.inlined_insns) as inlined_insns
from unit_functions f
join scope_units s on s.unit = f.unit
join functions d on d.function = f.function
where d.template = $template
group by f.function, d.name
having sum(f.insns) + sum(f.inlined_insns) > 0
order by 1;

-- name: template_inlined
-- What inlining left in a template's ($template) instances, by the template
-- (or function) the inlined ones are of.
select cast(t.template as varchar) as template, t.name, t.is_template, sum(i.insns) as insns, sum(i.copies) as copies,
       count(distinct i.from_function) as functions, min(cast(i.from_function as varchar)) as function
from inlinings i
join scope_units s on s.unit = i.unit
join functions d on d.function = i.into_function
join functions g on g.function = i.from_function
join templates t on t.template = g.template
where d.template = $template
group by t.template, t.name, t.is_template
order by 1;

-- name: request_line
-- A line ($file, $line) that requests instances: as request_lines has it;
-- and how many instances it requests itself, in any unit.
with lines as (
  select c.file, c.line,
         sum(case when c.phase = 'parse' then c.ns else 0 end) as parse_ns,
         sum(case when c.phase = 'passes' then c.ns else 0 end) as passes_ns,
         sum(c.est_ns) as est_ns, sum(c.samples) as samples, count(distinct c.unit) as units,
         min(c.function) as function
  from caused c
  where c.part = 'request' and c.file = $file and c.line = $line
  group by c.file, c.line
),
first as (
  select count(distinct q.instance) as first
  from request_nodes q
  join report.request_places qp on qp.unit = q.unit and qp.node = q.node
  join report.request_places pp on pp.unit = q.unit and pp.node = q.parent
  where qp.place_file = $file and qp.place_line = $line and qp.on_instance and not pp.on_instance
)
select cast(l.file as varchar) as file, n.display as path, n.project, l.line, t.text, d.name as function,
       cast(d.function as varchar) as function_id,
       l.parse_ns, l.passes_ns, l.est_ns, l.samples, l.units, (select count(*) from scope_units) as all_units,
       (select first from first) as first
from lines l
join report.file_names n on n.file = l.file
left join source_lines t on t.file = l.file and t.line = l.line
left join functions d on d.function = l.function;

-- name: pass_units
-- A pass ($pass) in each unit: its time with the passes nested in it
-- (without garbage collection), and how many times it ran.
select cast(r.unit as varchar) as unit, n.name, sum(r.self_ns) as passes_ns,
       sum(case when r.pass = $pass then r.count else 0 end) as count
from unit_passes r
join scope_units s on s.unit = r.unit
join pass_closure c on c.pass = r.pass
join report.unit_names n on n.unit = r.unit
where c.ancestor = $pass
group by r.unit, n.name
order by 1;

-- name: pass_functions
-- The functions a pass ($pass) and those nested in it spent time on, in one
-- unit ($unit) or all (''): the 200 largest, and the rest as one row (no
-- function, its name telling how many).
with picked as (select unit from scope_units where $unit is null or unit = $unit),
each as (
  select f.function, sum(f.ns) as ns
  from function_passes f
  join picked s on s.unit = f.unit
  join pass_closure c on c.pass = f.pass
  where c.ancestor = $pass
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
having count(*) > 0
order by 1 nulls last;

-- name: pass_nested
-- The passes nested in a pass ($pass), itself too: each one's own time, in
-- one unit ($unit) or all ('').
with picked as (select unit from scope_units where $unit is null or unit = $unit)
select cast(r.pass as varchar) as pass, sum(r.self_ns) as ns
from unit_passes r
join picked s on s.unit = r.unit
join pass_closure c on c.pass = r.pass
where c.ancestor = $pass
group by r.pass
order by 1;

-- name: source
-- A file ($file) as the source page shows it: its path, whether the session
-- keeps what is in it, and its own time as the Headers list has it where it
-- is a header.
select cast(f.file as varchar) as file, n.display as path, n.project, f.kept,
       h.file is not null as header, h.own_ns, h.est_ns, h.samples
from files f
join report.file_names n on n.file = f.file
left join header_cost h on h.file = f.file
where f.file = $file;

-- name: source_text
-- What is in a file ($file), line by line, as the build read it.
select line, text from source_lines where file = $file order by line;

-- name: source_units
-- The report's units that read a file ($file): its source (own) or by
-- #include.
select cast(r.unit as varchar) as unit, n.name, coalesce(r.source = $file, false) as own
from units r
join scope_units s on s.unit = r.unit
join report.unit_names n on n.unit = r.unit
where r.source = $file
   or r.unit in (select unit from include_nodes where file = $file)
order by n.name;

-- name: source_parts
-- What a file's ($file) lines took, in one unit ($unit) or all (''): the
-- bodies of the functions defined in it and their optimization, of those
-- its lines request too ('body', from line to end_line, by where they
-- start), what lines request ('requests', with the instances requested
-- first), what it declares and reading it ('declarations', 'reading', no
-- line).
with picked as (select unit from scope_units where $unit is null or unit = $unit),
here as (
  select c.* from caused c join picked k on k.unit = c.unit where c.file = $file
),
firsts as (
  select qp.place_line as line, count(distinct q.instance) as instances
  from request_nodes q
  join picked k on k.unit = q.unit
  join report.request_places qp on qp.unit = q.unit and qp.node = q.node
  join report.request_places pp on pp.unit = q.unit and pp.node = q.parent
  where qp.place_file = $file and qp.on_instance and not pp.on_instance
  group by qp.place_line
)
select 'body' as part, f.line, max(f.end_line) as end_line,
       cast(coalesce(min(case when w.itself then f.function end), min(f.function)) as varchar) as function,
       coalesce(min(case when w.itself then d.name end), min(d.name)) as name,
       sum(w.parse_ns) as parse_ns, sum(w.passes_ns) as passes_ns,
       cast(0 as bigint) as est_ns, cast(0 as bigint) as samples, cast(0 as bigint) as instances
from unit_functions f
join picked k on k.unit = f.unit
join functions d on d.function = f.function
join report.unit_function_places w on w.unit = f.unit and w.row = f.row
where f.file = $file and w.file = $file
group by f.line
union all
select 'requests', h.line, cast(null as int), cast(null as varchar), cast(null as varchar),
       sum(case when h.phase = 'parse' then h.ns else 0 end), sum(case when h.phase = 'passes' then h.ns else 0 end),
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
       sum(i.self_ns), cast(0 as bigint), cast(0 as bigint), cast(0 as bigint), cast(0 as bigint)
from include_nodes i join picked k on k.unit = i.unit where i.file = $file
order by 1, 2 nulls first;

-- name: source_includes
-- A file's ($file) #include lines, in one unit ($unit) or all (''): the file
-- each names, how the project includes it, whether its source is kept, and
-- the units that read it there and that read nothing there (it was read
-- before).
with picked as (select unit from scope_units where $unit is null or unit = $unit),
each as (
  select d.unit, d.line, d.to_file, bool_or(d.read) as read
  from include_directives d join picked k on k.unit = d.unit
  where d.from_file = $file
  group by d.unit, d.line, d.to_file
)
select e.line, cast(e.to_file as varchar) as file, coalesce(sp.spelled, n.display, '?') as name,
       coalesce(f.kept = 'kept', false) as kept,
       count(distinct case when e.read then e.unit end) as read,
       count(distinct case when not e.read then e.unit end) as skipped
from each e
left join report.file_names n on n.file = e.to_file
left join files f on f.file = e.to_file
left join report.file_spelled sp on sp.file = e.to_file
group by e.line, e.to_file, sp.spelled, n.display, f.kept
order by 1, 2;

-- name: source_includers
-- The #include lines of other files that name a file ($file), in one unit
-- ($unit) or all (''): where, and the units that read it there and that read
-- nothing there.
with picked as (select unit from scope_units where $unit is null or unit = $unit),
each as (
  select d.unit, d.from_file, d.line, bool_or(d.read) as read
  from include_directives d join picked k on k.unit = d.unit
  where d.to_file = $file
  group by d.unit, d.from_file, d.line
)
select cast(e.from_file as varchar) as file, n.display as path, coalesce(f.kept = 'kept', false) as kept, e.line,
       count(distinct case when e.read then e.unit end) as read,
       count(distinct case when not e.read then e.unit end) as skipped
from each e
join report.file_names n on n.file = e.from_file
left join files f on f.file = e.from_file
group by e.from_file, n.display, f.kept, e.line
order by 1, 4;
