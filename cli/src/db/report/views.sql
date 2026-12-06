-- SPDX-License-Identifier: Apache-2.0
--
-- Views that the reports are made of, not what their numbers are: names as
-- shown, the include map's edges, the parts of the trees of requests. They
-- are over the views of views.sql, and those may read them, in the schema
-- report; gnumonic schema does not tell of them.

-- Files as reports show them: relative to the project's directory when below
-- it; and whether they are of the project.
create view report.file_names as
select f.file,
       case when starts_with(f.path, c.project_root || '/')
            then substr(f.path, character_length(c.project_root) + 2)
            else f.path end as display,
       f.file in (select file from project_files) as project
from files f
cross join scope_settings c;

-- Runs as reports name them: the source as shown, with what tells compiles of
-- the same source apart; a unit without a source by its compiler and pid.
create view report.unit_names as
select r.unit,
       coalesce(n.display, '<' || coalesce(c.frontend, '?') || ' pid ' || cast(r.pid as varchar) || '>')
         || coalesce(' [' || r.variant || ']', '') as name
from units r
left join report.file_names n on n.file = r.source
left join compilers c on c.compiler = r.compiler;

-- The includes the project's files have, over the report's units, numbered:
-- what the include map draws.
create view report.include_edges as
with e as (
  select distinct d.from_file, d.to_file
  from include_directives d
  join scope_units s on s.unit = d.unit
  join project_files p on p.file = d.from_file
  where d.to_file is not null and d.from_file <> d.to_file
)
select cast(row_number() over (order by from_file, to_file) - 1 as int) as edge, from_file, to_file
from e;

-- Files from outside of the project as #include <...> names them most in the
-- report's units (<vector>): shorter than their paths.
create view report.file_spelled as
with spellings as (
  select d.to_file as file, d.spelled, count(*) as n
  from include_directives d join scope_units s on s.unit = d.unit
  where d.angle and d.to_file is not null
  group by d.to_file, d.spelled
)
select t.file, '<' || t.spelled || '>' as spelled
from (
  select file, spelled, row_number() over (partition by file order by n desc, spelled) as k from spellings
) t
join report.file_names n on n.file = t.file
where t.k = 1 and not n.project;

-- Of each node of request_nodes, the bodies of the functions processed for
-- it (parsing them, of units that tell requests) and their optimization.
create view report.node_bodies as
select f.unit, f.request_node as node, sum(w.parse_ns) as parse_ns, sum(w.passes_ns) as passes_ns
from unit_functions f join report.unit_function_places w on w.unit = f.unit and w.row = f.row
where f.request_node is not null
group by f.unit, f.request_node;

-- The nodes of request_nodes on an instance's way, with the way above each
-- (parent_path, null below a place): the trees by place, as they are merged
-- over units.
create view report.request_ways as
select q.unit, q.node, q.path_id, case when pp.on_instance then p.path_id end as parent_path,
       qp.place_file, qp.place_line, q.kind, q.instance
from request_nodes q
join report.request_places qp on qp.unit = q.unit and qp.node = q.node
left join request_nodes p on p.unit = q.unit and p.node = q.parent
left join report.request_places pp on pp.unit = p.unit and pp.node = p.node
where qp.on_instance;

-- Of each of the report's units and each file it read: what the file brings
-- in that unit, the file and the files reached from its #include directives
-- (include_reach, also by those that read nothing), each with all that is of
-- it there: reading it (include_nodes.self_ns), parsing and optimizing what
-- is of it (file_itself). What the include map and header_reach_cost tell.
create view report.unit_reach_cost as
with own as (
  select unit, file, sum(read_ns) as read_ns, sum(parse_ns) as parse_ns, sum(passes_ns) as passes_ns from (
    select i.unit, i.file, i.self_ns as read_ns, 0 as parse_ns, 0 as passes_ns
    from include_nodes i join scope_units s on s.unit = i.unit
    union all
    select t.unit, t.file, 0, t.parse_ns, t.passes_ns from file_itself t
  ) x group by unit, file
)
select r.unit, r.file, count(*) as files, coalesce(sum(o.read_ns), 0) as preprocess_ns,
       coalesce(sum(o.parse_ns), 0) as parse_ns, coalesce(sum(o.passes_ns), 0) as passes_ns
from include_reach r
join scope_units s on s.unit = r.unit
left join own o on o.unit = r.unit and o.file = r.below
group by r.unit, r.file;

-- Of each node of request_nodes, where its way starts in the source: the
-- place at the top (its file and line, and the innermost function whose body
-- that line is in), and whether an instance is on the way from the top to
-- it, itself included (else it is of the place's file itself). Only the top
-- of a way is a place or a file: below it, all are instances.
create view report.request_places as
select q.unit, q.node, r.file as place_file, case when r.file is not null then r.line end as place_line,
       r.function as place_function, q.node <> q.root_node or q.instance is not null as on_instance
from request_nodes q
join scope_units s on s.unit = q.unit
join request_nodes r on r.unit = q.unit and r.node = q.root_node;

-- Of each function of each unit (a row of unit_functions), where its body and
-- optimization are told: where the code is that caused it. Of an instance,
-- where it is requested first: the place at the top of its way, its line and
-- the innermost function around (report.request_places). Of any other,
-- where it is defined, and the function itself (itself). A function's rows
-- go by one of them: the first with a request, else the first with a body; a
-- copy GCC made (.isra, .constprop) by its function's. None of one with no body and no
-- optimization. With what is told there: parsing its body (parse_ns, only of
-- units that tell requests: in others parsing is not told by places)
-- and optimizing it (passes_ns).
create view report.unit_function_places as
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
  left join report.request_places p on p.unit = a.unit and p.node = a.request_node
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
