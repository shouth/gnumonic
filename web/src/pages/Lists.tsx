// SPDX-License-Identifier: Apache-2.0
//
// Every item of a kind, in one table, as the session's database answers:
// units, headers, templates, the lines that request instances, functions and
// passes. Each list asks for all of its rows; sorting, searching and
// filtering by files are the page's.

import { useMemo, type ReactNode } from "react";
import { useFileFilter } from "../components/Filter";
import { Table } from "../components/Table";
import { CppName, Name, PageHead } from "../components/ui";
import { abbreviate, bytes, dur, functionParts, partlyEstimated, pathParts, pct } from "../format";
import { baked } from "../db/api";
import { useFiles, useNamed, type Files } from "./hooks";

const loading = <div className="splash loading muted">Loading…</div>;

/** A list's page once its rows and the files are there. */
function ListPage<R>({ title, name, noun, children }: { title: string; name: string; noun: string; children: (rows: R[], files: Files) => ReactNode }) {
  const rows = useNamed<R>(name);
  const files = useFiles();
  return (
    <div className="page">
      <PageHead title={title} />
      {rows && <Kept list={name} rows={rows.length} noun={noun} />}
      {rows && files ? children(rows, files) : loading}
    </div>
  );
}

/** In a report in one file, which keeps the largest rows of a list: how many of how many. */
function Kept({ list, rows, noun }: { list: string; rows: number; noun: string }) {
  const sizes = useNamed<{ list: string; n: number }>(baked() ? "list_sizes" : "", {});
  const all = sizes?.find((s) => s.list === list)?.n;
  if (!baked() || all === undefined || all <= rows) return null;
  return (
    <p className="note">
      The largest {rows.toLocaleString("en-US")} of {all.toLocaleString("en-US")} {noun}: this report keeps the largest of each list. <span className="mono">gnumonic serve</span> shows all, and the pages of each.
    </p>
  );
}

interface RunRow {
  run: string;
  name: string;
  start_ns: number;
  end_ns: number;
  share_ns: number;
  peak_rss_bytes: number;
  errors: boolean;
  in_report: boolean;
  front_ns: number;
  back_ns: number;
}

export function UnitsPage({ wall }: { wall: number }) {
  const rows = useNamed<RunRow>("runs");
  const units = useMemo(() => rows?.filter((r) => r.in_report) ?? null, [rows]);
  const time = (u: RunRow) => u.end_ns - u.start_ns;
  return (
    <div className="page">
      <PageHead title="Units" />
      {units ? (
        <Table<RunRow>
          inUrl
          rows={units}
          rowKey={(u) => u.run}
          href={(u) => `#/units/${u.run}`}
          noun="units"
          sort="wall"
          search={(u) => u.name}
          columns={[
            {
              id: "name", label: "Unit", value: (u) => u.name,
              render: (u) => (
                <span className="mono" title={u.name}>
                  <Name parts={pathParts(u.name)} />
                  {u.errors && <span className="err"> errors</span>}
                </span>
              ),
            },
            {
              id: "wall", label: "Wall", num: true, bar: true,
              title: "From the start to the end of the compiler run: the front end (blue), optimization and code generation (orange), and the other phases (gray)",
              value: time,
              parts: (u) => [
                { value: u.front_ns, tone: "front" },
                { value: u.back_ns, tone: "back" },
                { value: Math.max(0, time(u) - u.front_ns - u.back_ns), tone: "other" },
              ],
              render: (u) => dur(time(u)),
            },
            { id: "share", label: "Of the build", num: true, title: "The build's wall time divided among the compilers running at each instant", value: (u) => u.share_ns, render: (u) => pct(u.share_ns, wall) },
            { id: "rss", label: "Peak memory", num: true, title: "Peak RSS", value: (u) => u.peak_rss_bytes, render: (u) => bytes(u.peak_rss_bytes) },
          ]}
        />
      ) : (
        loading
      )}
    </div>
  );
}

interface FunctionRow {
  function: string;
  name: string;
  file: string | null;
  front_ns: number;
  passes_ns: number;
  units: number;
  insns: number;
  code_units: number;
  inlined_insns: number;
  inlined_copies: number;
  inlined_units: number;
}

/** Functions by their time; or, to tell what their optimization takes the time of, by the code they were compiled to. */
export function FunctionsPage({ by }: { by: "time" | "code" }) {
  // A report in one file keeps the functions largest by time only.
  const modes = baked() ? undefined : (
    <nav className="modes" aria-label="List functions by">
      <a href="#/functions" className={by === "time" ? "active" : undefined}>Time</a>
      <a href="#/functions/code" className={by === "code" ? "active" : undefined} title="The instructions GCC compiled them to, and those that inlining copied of them into others: what their optimization takes the time of">
        Code
      </a>
    </nav>
  );
  return (
    <ListPage<FunctionRow> title="Functions" name="functions" noun="functions">
      {(rows, files) => (by === "time" ? <FunctionsByTime rows={rows} files={files} modes={modes} /> : <FunctionsByCode rows={rows} files={files} modes={modes} />)}
    </ListPage>
  );
}

const fnName = (f: FunctionRow) => (
  <span className="mono">
    <CppName parts={functionParts(f.name)} />
  </span>
);

function FunctionsByTime({ rows, files, modes }: { rows: FunctionRow[]; files: Files; modes: ReactNode }) {
  const time = (f: FunctionRow) => f.front_ns + f.passes_ns;
  const { rows: shown, control } = useFileFilter(files, rows, (f) => files.number(f.file), { of: "itself", value: time, format: dur });
  return (
    <Table<FunctionRow>
      inUrl
      filter={control}
      tools={modes}
      rows={shown}
      rowKey={(f) => f.function}
      href={(f) => `#/functions/${f.function}`}
      noun="functions"
      sort="itself"
      search={(f) => f.name}
      columns={[
        { id: "name", label: "Function", value: (f) => f.name, render: fnName },
        {
          id: "itself", label: "Time", num: true, bar: true,
          title: "The front end's time in its body (blue) and its optimization (orange), summed over units; measured, and rows do not overlap",
          parts: (f) => [
            { value: f.front_ns, tone: "front" },
            { value: f.passes_ns, tone: "back" },
          ],
          value: time,
          render: (f) => dur(time(f)),
        },
        { id: "units", label: "Units", num: true, title: "Units that process it", value: (f) => f.units },
      ]}
    />
  );
}

/**
 * Functions by the code GCC compiled them to: their own instructions, over
 * the units that compiled them, and those that inlining copied of them into
 * other functions, which are in those functions' own, too.
 */
function FunctionsByCode({ rows, files, modes }: { rows: FunctionRow[]; files: Files; modes: ReactNode }) {
  const withCode = useMemo(() => rows.filter((f) => f.insns + f.inlined_insns > 0), [rows]);
  const { rows: shown, control } = useFileFilter(files, withCode, (f) => files.number(f.file), { of: "its own instructions", value: (f) => f.insns, format: (n) => n.toLocaleString("en-US") });
  const n = (x: number) => x.toLocaleString("en-US");
  return (
    <Table<FunctionRow>
      inUrl
      filter={control}
      tools={modes}
      rows={shown}
      rowKey={(f) => f.function}
      href={(f) => `#/functions/${f.function}`}
      noun="functions"
      sort="code"
      search={(f) => f.name}
      columns={[
        { id: "name", label: "Function", value: (f) => f.name, render: fnName },
        {
          id: "code", label: "Instructions", num: true, bar: true,
          title:
            "What GCC compiled it to, but debug instructions, summed over units: its own (solid), and the copies inlining left of it in other functions (hatched). " +
            "Inlined copies are in those functions' own instructions as well: rows overlap",
          value: (f) => f.insns + f.inlined_insns,
          parts: (f) => [
            { value: f.insns, tone: "back" },
            { value: f.inlined_insns, tone: "back", hatched: true },
          ],
          render: (f) => n(f.insns + f.inlined_insns),
        },
        { id: "own", label: "Its own", num: true, title: "The instructions it was compiled to, summed over the units that compiled it", value: (f) => f.insns, render: (f) => (f.insns ? n(f.insns) : "–") },
        { id: "units", label: "Units", num: true, title: "Units that compiled it", value: (f) => f.code_units, render: (f) => f.code_units || "–" },
        { id: "inlined", label: "Inlined", num: true, title: "The instructions of the copies of it that inlining left in other functions, with what was inlined into those", value: (f) => f.inlined_insns, render: (f) => (f.inlined_insns ? n(f.inlined_insns) : "–") },
        { id: "copies", label: "Copies", num: true, title: "Copies of it that inlining left in other functions", value: (f) => f.inlined_copies, render: (f) => (f.inlined_copies ? n(f.inlined_copies) : "–") },
        { id: "into", label: "In units", num: true, title: "Units with copies of it inlined", value: (f) => f.inlined_units, render: (f) => f.inlined_units || "–" },
      ]}
    />
  );
}

interface TemplateRow {
  template: string;
  name: string;
  file: string | null;
  own_est_ns: number;
  est_ns: number;
  samples: number;
  passes_ns: number;
  units: number;
  instances: number;
}

export function TemplatesPage() {
  const time = (t: TemplateRow) => t.own_est_ns + t.passes_ns;
  return (
    <ListPage<TemplateRow> title="Templates" name="templates" noun="templates">
      {(rows, files) => <Templates rows={rows} files={files} time={time} />}
    </ListPage>
  );
}

function Templates({ rows, files, time }: { rows: TemplateRow[]; files: Files; time: (t: TemplateRow) => number }) {
  const { rows: shown, control } = useFileFilter(files, rows, (t) => files.number(t.file), { of: "itself", value: (t) => t.own_est_ns, format: dur });
  return (
    <Table<TemplateRow>
      inUrl
      rows={shown}
      rowKey={(t) => t.template}
      href={(t) => `#/templates/${t.template}`}
      noun="templates"
      filter={control}
      sort="own"
      search={(t) => t.name}
      columns={[
        { id: "name", label: "Template", value: (t) => t.name, render: (t) => <span className="mono"><CppName parts={functionParts(abbreviate(t.name))} full={t.name} /></span> },
        {
          id: "own", label: "Time", num: true, bar: true,
          title: "The front end's time processing its instances, without the instances they request (blue, estimated from samples), and optimizing those that are functions (orange), summed over units; rows do not overlap",
          value: time,
          parts: (t) => [{ value: t.own_est_ns, tone: "front", hatched: true }, { value: t.passes_ns, tone: "back" }],
          // Of so many of its samples as its time is of the whole.
          render: (t) => partlyEstimated(time(t), t.own_est_ns, (t.samples * t.own_est_ns) / Math.max(t.est_ns, 1)),
        },
        { id: "instances", label: "Instances", num: true, title: "Distinct instances (with which arguments) that units instantiate; – when it is only matched", value: (t) => t.instances, render: (t) => t.instances || "–" },
        { id: "units", label: "Units", num: true, title: "Units that instantiate it or match it", value: (t) => t.units },
      ]}
    />
  );
}

interface HeaderRow {
  file: string;
  path: string;
  spelled: string | null;
  front_ns: number;
  est_ns: number;
  est_samples: number;
  passes_ns: number;
  units: number;
}

export function HeadersPage() {
  return (
    <ListPage<HeaderRow> title="Headers" name="headers" noun="headers">
      {(rows, files) => <Headers rows={rows} files={files} />}
    </ListPage>
  );
}

function Headers({ rows, files }: { rows: HeaderRow[]; files: Files }) {
  const time = (h: HeaderRow) => h.front_ns + h.passes_ns;
  const { rows: shown, control } = useFileFilter(files, rows, (h) => files.number(h.file), { of: "itself", value: time, format: dur });
  return (
    <Table<HeaderRow>
      inUrl
      rows={shown}
      rowKey={(h) => h.file}
      href={(h) => `#/headers/${h.file}`}
      noun="headers"
      filter={control}
      sort="own"
      search={(h) => h.path + (h.spelled ? " " + h.spelled : "")}
      columns={[
        { id: "name", label: "Header", value: (h) => h.path, render: (h) => <span className="mono" title={h.path}><Name parts={pathParts(h.spelled ?? h.path)} /></span> },
        {
          id: "own", label: "Time", num: true, bar: true,
          title: "The front end's time for the header, without the files it includes (reading it, its functions' bodies and what it declares; blue), and optimizing the functions defined in it (orange); not the instances of templates its lines request, which are where they are requested first; summed over units; rows do not overlap",
          value: time,
          parts: (h) => [{ value: h.front_ns, tone: "front" }, { value: h.passes_ns, tone: "back" }],
          render: (h) => partlyEstimated(time(h), h.est_ns, h.est_samples),
        },
        { id: "units", label: "Units", num: true, title: "Units whose includes lead to it", value: (h) => h.units },
      ]}
    />
  );
}

interface LineRow {
  file: string;
  path: string;
  line: number;
  text: string | null;
  function: string | null;
  front_ns: number;
  back_ns: number;
  est_ns: number;
  samples: number;
  units: number;
}

/**
 * The lines of the sources that request instances of templates first, by what that brings in over all units: the
 * instances and all they request in turn, and their optimization.
 */
export function RequestsPage() {
  return (
    <ListPage<LineRow> title="Requests" name="request_lines" noun="lines">
      {(rows, files) => <Requests rows={rows} files={files} />}
    </ListPage>
  );
}

function Requests({ rows, files }: { rows: LineRow[]; files: Files }) {
  const brings = (l: LineRow) => l.front_ns + l.back_ns;
  const { rows: shown, control } = useFileFilter(files, rows, (l) => files.number(l.file), { of: "brings", value: brings, format: dur });
  const place = (l: LineRow) => `${l.path}:${l.line}`;
  return (
    <Table<LineRow>
      inUrl
      rows={shown}
      rowKey={place}
      href={(l) => `#/requests/${l.file}/${l.line}`}
      noun="lines"
      filter={control}
      sort="brings"
      search={(l) => place(l) + (l.text ? " " + l.text : "") + (l.function ? " " + l.function : "")}
      columns={[
        {
          id: "name", label: "Line", value: place,
          render: (l) => (
            <span className="mono" title={place(l) + (l.function ? "\nin " + l.function : "")}>
              <Name parts={pathParts(place(l))} />
              {l.text && <span className="muted"> {l.text.trim()}</span>}
            </span>
          ),
        },
        {
          id: "brings", label: "Requested", num: true, bar: true,
          title: "The instances of templates this line requests first, and all they request in turn: the front end's time for them (blue, in part estimated from samples) and optimizing those that are functions (orange), summed over units; not the line's own parsing; rows do not overlap",
          value: brings,
          parts: (l) => [{ value: l.front_ns, tone: "front" }, { value: l.back_ns, tone: "back" }],
          render: (l) => partlyEstimated(brings(l), l.est_ns, l.samples),
        },
        { id: "units", label: "Units", num: true, title: "Units in which it requests any", value: (l) => l.units },
      ]}
    />
  );
}

interface PassRow {
  pass: string;
  name: string;
  parent: string;
  within: string;
  self_ns: number;
  incl_ns: number;
  runs: number;
}

export function PassesPage() {
  const rows = useNamed<PassRow>("passes");
  return (
    <div className="page">
      <PageHead title="Passes" />
      {rows && <Kept list="passes" rows={rows.length} noun="passes" />}
      {rows ? (
        <Table<PassRow>
          inUrl
          rows={rows}
          rowKey={(r) => r.pass}
          href={(r) => `#/passes/${r.pass}`}
          noun="passes"
          sort="self"
          search={(r) => r.name + " " + r.within}
          columns={[
            { id: "name", label: "Pass", value: (r) => r.name, render: (r) => <span className="mono" title={r.within + " / " + r.name}><Name parts={["", r.name, ` in ${r.parent}`]} /></span> },
            { id: "self", label: "Itself", num: true, bar: true, tone: "pass", title: "The pass alone, summed over units; without garbage collection", value: (r) => r.self_ns, render: (r) => dur(r.self_ns) },
            { id: "incl", label: "With nested", num: true, title: "With the passes nested in it, summed over units; without garbage collection", value: (r) => r.incl_ns, render: (r) => dur(r.incl_ns) },
            { id: "runs", label: "Runs", num: true, title: "Times it ran, over all units (once per function for most passes)", value: (r) => r.runs },
          ]}
        />
      ) : (
        loading
      )}
    </div>
  );
}
