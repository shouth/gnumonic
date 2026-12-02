-- SPDX-License-Identifier: Apache-2.0
--
-- What the numbers of gnumonic's reports are, as views over the tables.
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
-- configure checks. A run without a source is only in a report of everything.
create view scope_units as
select r.run
from runs r
left join scope_files s on s.file = r.source
where r.kind = 'unit'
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

-- Units of the report with their wall and CPU time and the time of each
-- phase (in run_phases).
create view unit_cost as
select r.run, n.display as source, r.end_ns - r.start_ns as wall_ns,
       r.user_ns + r.sys_ns as cpu_ns, r.peak_rss_bytes, r.errors
from runs r
join scope_units u on u.run = r.run
left join file_names n on n.file = r.source;

-- Functions of the report's units by their own time: the front end's in
-- their bodies and the optimization passes' on them, summed over the units
-- that process them; in how many units. Rows do not overlap.
create view function_cost as
select f.function, min(d.name) as name,
       sum(coalesce(f.body_ns, 0)) as front_ns,
       sum(f.passes_ns) as passes_ns,
       sum(coalesce(f.body_ns, 0)) + sum(f.passes_ns) as own_ns,
       count(distinct f.run) as units
from run_functions f
join scope_units u on u.run = f.run
join functions d on d.function = f.function
where f.passes_ns > 0 or (f.body_ns is not null and d.body_kind <> 'template')
group by f.function;
