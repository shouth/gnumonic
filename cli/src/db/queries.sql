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
select path, exclude from scope_paths;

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
