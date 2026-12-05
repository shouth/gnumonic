-- SPDX-License-Identifier: Apache-2.0
--
-- Views that the reports are made of, not what their numbers are: names as
-- shown, the include map's edges, the parts of the trees of requests. They
-- are over the views of views.sql; gnumonic schema does not tell of them.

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
       sum(case when r.requests then coalesce(f.self_body_ns, 0) else 0 end) as front_ns, sum(f.passes_ns) as back_ns
from run_functions f join runs r on r.run = f.run
where f.request_node is not null
group by f.run, f.request_node;

-- The nodes of request_nodes on an instance's way, with the way above each
-- (parent_path, null below a place): the trees by place, as they are merged
-- over runs.
create view request_ways as
select q.run, q.node, q.path_id, case when p.on_instance then p.path_id end as parent_path,
       q.place_file, q.place_line, q.kind, q.instance
from request_nodes q
left join request_nodes p on p.run = q.run and p.node = q.parent
where q.on_instance;
