// SPDX-License-Identifier: Apache-2.0
//
// Every item of a kind, in one table.

import { useMemo, type ReactNode } from "react";
import { useFileFilter } from "../components/Filter";
import { timeOfFn, type FnEntry, type HeaderEntry, type Model, type TemplateEntry } from "../data/model";
import { abbreviate, bytes, dur, functionParts, headerTime, partlyEstimated, pathParts, pct, plural } from "../format";
import { href } from "../route";
import { Table } from "../components/Table";
import { phaseParts } from "../data/flame";
import { CppName, Name, PageHead } from "../components/ui";

export function UnitName({ m, u }: { m: Model; u: number }) {
  return (
    <span className="mono" title={m.unitName(u)}>
      <Name parts={pathParts(m.unitName(u))} />
      {m.view.units.errors[u] && <span className="err"> errors</span>}
    </span>
  );
}

// Every list has the same four columns: the name, the time as a bar, and two
// numbers about it.

export function UnitsPage({ m }: { m: Model }) {
  const U = m.view.units;
  const phases = useMemo(() => new Map(m.units.map((u) => [u, phaseParts(m, u)])), [m]);
  return (
    <div className="page">
      <PageHead title="Units" />
      <Table<number>
        inUrl
        rows={m.units}
        rowKey={(u) => u}
        href={href.unit}
        noun="units"
        sort="wall"
        search={(u) => m.unitName(u)}
        columns={[
          { id: "name", label: "Unit", value: (u) => m.unitName(u), render: (u) => <UnitName m={m} u={u} /> },
          {
            id: "wall", label: "Wall", num: true, bar: true,
            title: "From the start to the end of the compiler run: the front end (blue), optimization and code generation (orange), and the other phases (gray)",
            value: (u) => m.wall(u),
            parts: (u) => phases.get(u)!,
            render: (u) => dur(m.wall(u)),
          },
          { id: "share", label: "Of the build", num: true, title: "The build's wall time divided among the compilers running at each instant", value: (u) => U.share_ns[u], render: (u) => pct(U.share_ns[u], m.view.build.wall_ns) },
          { id: "rss", label: "Peak memory", num: true, title: "Peak RSS", value: (u) => U.peak_rss_bytes[u], render: (u) => bytes(U.peak_rss_bytes[u]) },
        ]}
      />
    </div>
  );
}

const unitsOfFn = (f: FnEntry) => Math.max(f.units.size, f.bodies?.units ?? 0);

/**
 * Functions by their time; or, to tell what their optimization takes the
 * time of, by the code they were compiled to.
 */
export function FunctionsPage({ m, by }: { m: Model; by: "time" | "code" }) {
  return (
    <div className="page">
      <PageHead title="Functions" />
      {by === "time" ? <FunctionsByTime m={m} modes={<Modes by={by} />} /> : <FunctionsByCode m={m} modes={<Modes by={by} />} />}
    </div>
  );
}

/** What the list of functions is by. */
function Modes({ by }: { by: "time" | "code" }) {
  return (
    <nav className="modes" aria-label="List functions by">
      <a href={href.functions} className={by === "time" ? "active" : undefined}>Time</a>
      <a href={href.functionsByCode} className={by === "code" ? "active" : undefined} title="The instructions GCC compiled them to, and those that inlining copied of them into others: what their optimization takes the time of">Code</a>
    </nav>
  );
}

function FunctionsByTime({ m, modes }: { m: Model; modes: ReactNode }) {
  const { rows, control } = useFileFilter(m, m.fns, (f) => f.file, { of: "itself", value: timeOfFn, format: dur });
  // What is of no function that some unit optimizes: it is in no row.
  const rest = useMemo(() => {
    const all = m.groups.reduce((a, g) => a + g.total + g.frontEnd, 0);
    return all - m.fns.reduce((a, f) => a + timeOfFn(f), 0);
  }, [m]);
  return (
    <>
      <Table<FnEntry>
        inUrl
        filter={control}
        tools={modes}
        rows={rows}
        rowKey={(f) => f.key}
        href={(f) => href.fn(f.key)}
        noun="functions"
        sort="itself"
        search={(f) => m.str(f.name)}
        columns={[
          { id: "name", label: "Function", value: (f) => m.str(f.name), render: (f) => <span className="mono"><CppName parts={functionParts(m.str(f.name))} /></span> },
          {
            id: "itself", label: "Time", num: true, bar: true,
            title: "The front end's time in its body (blue) and its optimization (orange), summed over units; measured, and rows do not overlap",
            parts: (f) => [
              { value: timeOfFn(f) - f.total, tone: "front" },
              { value: f.total, tone: "back" },
            ],
            value: timeOfFn,
            render: (f) => dur(timeOfFn(f)),
          },
          { id: "units", label: "Units", num: true, title: "Units that process it", value: unitsOfFn },
        ]}
      />
      {rest > 0 && (
        <div className="notes">
          <p className="note">Not in these: {dur(rest)} of the front end in the bodies of functions that cannot be told apart.</p>
        </div>
      )}
    </>
  );
}

/**
 * Functions by the code GCC compiled them to: their own instructions, over
 * the units that compiled them, and those that inlining copied of them into
 * other functions, which are in those functions' own, too.
 */
function FunctionsByCode({ m, modes }: { m: Model; modes: ReactNode }) {
  const withCode = useMemo(() => m.fns.filter((f) => f.code), [m]);
  const { rows, control } = useFileFilter(m, withCode, (f) => f.file, { of: "its own instructions", value: (f) => f.code!.insns, format: (n) => n.toLocaleString("en-US") });
  const code = (f: FnEntry) => f.code!;
  const n = (x: number) => x.toLocaleString("en-US");
  return (
      <Table<FnEntry>
        inUrl
        filter={control}
        tools={modes}
        rows={rows}
        rowKey={(f) => f.key}
        href={(f) => href.fn(f.key)}
        noun="functions"
        sort="code"
        search={(f) => m.str(f.name)}
        columns={[
          { id: "name", label: "Function", value: (f) => m.str(f.name), render: (f) => <span className="mono"><CppName parts={functionParts(m.str(f.name))} /></span> },
          {
            id: "code", label: "Instructions", num: true, bar: true,
            title:
              "What GCC compiled it to, but debug instructions, summed over units: its own (solid), and the copies inlining left of it in other functions (hatched). " +
              "Inlined copies are in those functions' own instructions as well: rows overlap",
            value: (f) => code(f).insns + code(f).inlinedInsns,
            parts: (f) => [
              { value: code(f).insns, tone: "back" },
              { value: code(f).inlinedInsns, tone: "back", hatched: true },
            ],
            render: (f) => n(code(f).insns + code(f).inlinedInsns),
          },
          { id: "own", label: "Its own", num: true, title: "The instructions it was compiled to, summed over the units that compiled it", value: (f) => code(f).insns, render: (f) => (code(f).insns ? n(code(f).insns) : "–") },
          { id: "units", label: "Units", num: true, title: "Units that compiled it", value: (f) => code(f).units, render: (f) => code(f).units || "–" },
          { id: "inlined", label: "Inlined", num: true, title: "The instructions of the copies of it that inlining left in other functions, with what was inlined into those", value: (f) => code(f).inlinedInsns, render: (f) => (code(f).inlinedInsns ? n(code(f).inlinedInsns) : "–") },
          { id: "copies", label: "Copies", num: true, title: "Copies of it that inlining left in other functions", value: (f) => code(f).inlinedCopies, render: (f) => (code(f).inlinedCopies ? n(code(f).inlinedCopies) : "–") },
          { id: "into", label: "In units", num: true, title: "Units with copies of it inlined", value: (f) => code(f).inlinedUnits, render: (f) => code(f).inlinedUnits || "–" },
        ]}
      />
  );
}

export const TEMPLATE_KINDS = ["function template", "class template", "template", "variable template"];

export function TemplatesPage({ m }: { m: Model }) {
  const { rows, control } = useFileFilter(m, m.templates, (t) => t.file, { of: "itself", value: (t) => t.own, format: dur });
  const T = m.view.templates;
  return (
    <div className="page">
      <PageHead title="Templates" />
      <Table<TemplateEntry>
        inUrl
        rows={rows}
        rowKey={(t) => t.name}
        href={(t) => href.template(t.name)}
        noun="templates"
        filter={control}
        sort="own"
        search={(t) => m.str(t.name)}
        columns={[
          { id: "name", label: "Template", value: (t) => m.str(t.name), render: (t) => <span className="mono"><CppName parts={functionParts(abbreviate(m.str(t.name)))} full={m.str(t.name)} /></span> },
          {
            id: "own", label: "Time", num: true, bar: true,
            title: "The front end's time processing its instances, without the instances they request (blue, estimated from samples), and optimizing those that are functions (orange), summed over units; rows do not overlap",
            value: (t) => t.own + (m.groupMap.get(t.name)?.total ?? 0),
            parts: (t) => [{ value: t.own, tone: "front", hatched: true }, { value: m.groupMap.get(t.name)?.total ?? 0, tone: "back" }],
            // Of so many of its samples as its time is of the whole.
            render: (t) => partlyEstimated(t.own + (m.groupMap.get(t.name)?.total ?? 0), t.own, (t.samples * t.own) / Math.max(t.front, 1)),
          },
          { id: "instances", label: "Instances", num: true, title: "Distinct instances (with which arguments) that units instantiate; – when it is only matched", value: (t) => t.instances, render: (t) => t.instances || "–" },
          { id: "units", label: "Units", num: true, title: "Units that instantiate it or match it", value: (t) => t.units },
        ]}
      />
      {T.few_samples + T.omitted > 0 && (
        <div className="notes">
          <p className="note">
            Of {T.all_samples.toLocaleString("en-US")} samples of requested templates ({dur(T.all_ns)}).
            {T.few_samples > 0 && ` ${plural(T.few_samples, "other")} with too few samples to tell their time.`}
            {T.omitted > 0 && ` ${plural(T.omitted, "other")} not in this report (--limit templates=all keeps them).`}
          </p>
        </div>
      )}
    </div>
  );
}

export function HeadersPage({ m }: { m: Model }) {
  const { rows, control } = useFileFilter(m, m.headers, (h) => h.file, { of: "itself", value: (h) => h.own + h.back.own, format: dur });
  return (
    <div className="page">
      <PageHead title="Headers" />
      <Table<HeaderEntry>
        inUrl
        rows={rows}
        rowKey={(h) => h.file}
        href={(h) => href.header(h.file)}
        noun="headers"
        filter={control}
        sort="own"
        search={(h) => m.str(h.file)}
        columns={[
          { id: "name", label: "Header", value: (h) => m.str(h.file), render: (h) => <span className="mono" title={m.str(h.file)}><Name parts={pathParts(m.fileName(h.file))} /></span> },
          {
            id: "own", label: "Time", num: true, bar: true,
            title: "The front end's time for the header, without the files it includes (reading it, its functions' bodies and what it declares; blue), and optimizing the functions defined in it (orange); not the instances of templates its lines request, which are where they are requested first; summed over units; rows do not overlap",
            value: (h) => h.own + h.back.own,
            parts: (h) => [{ value: h.own, tone: "front" }, { value: h.back.own, tone: "back" }],
            render: (h) => headerTime(h, "own", true),
          },
          { id: "units", label: "Units", num: true, title: "Units whose includes lead to it", value: (h) => h.byUnit.size },
        ]}
      />
    </div>
  );
}

/**
 * The lines of the sources that request instances of templates first, by what that brings in over all units: the
 * instances and all they request in turn, and their optimization.
 */
export function RequestsPage({ m }: { m: Model }) {
  const L = m.requestLines();
  const all = useMemo(() => L.file.map((_, i) => i), [L]);
  const brings = (i: number) => L.front_ns[i] + L.back_ns[i];
  const { rows, control } = useFileFilter(m, all, (i) => L.file[i], { of: "brings", value: brings, format: dur });
  const place = (i: number) => `${m.str(L.file[i])}:${L.line[i]}`;
  return (
    <div className="page">
      <PageHead title="Requests" />
      <Table<number>
        inUrl
        rows={rows}
        rowKey={(i) => place(i)}
        href={href.requestLine}
        noun="lines"
        filter={control}
        sort="brings"
        search={(i) => place(i) + (L.text[i] >= 0 ? " " + m.str(L.text[i]) : "") + (L.function[i] >= 0 ? " " + m.str(L.function[i]) : "")}
        columns={[
          {
            id: "name", label: "Line", value: place,
            render: (i) => (
              <span className="mono" title={place(i) + (L.function[i] >= 0 ? "\nin " + m.str(L.function[i]) : "")}>
                <Name parts={pathParts(`${m.fileName(L.file[i])}:${L.line[i]}`)} />
                {L.text[i] >= 0 && <span className="muted"> {m.str(L.text[i]).trim()}</span>}
              </span>
            ),
          },
          {
            id: "brings", label: "Brings in", num: true, bar: true,
            title: "The instances of templates this line requests first, and all they request in turn: the front end's time for them (blue, in part estimated from samples) and optimizing those that are functions (orange), summed over units; not the line's own parsing; rows do not overlap",
            value: brings,
            parts: (i) => [{ value: L.front_ns[i], tone: "front" }, { value: L.back_ns[i], tone: "back" }],
            render: (i) => partlyEstimated(brings(i), L.estimated_ns[i], L.samples[i]),
          },
          { id: "units", label: "Units", num: true, title: "Units in which it requests any", value: (i) => L.units[i] },
        ]}
      />
    </div>
  );
}

interface PassRow {
  node: number;
  name: string;
  parent: string;
  within: string;
  self: number;
  inclusive: number;
  runs: number;
}

export function PassesPage({ m }: { m: Model }) {
  const rows = useMemo(() => {
    const tree = m.view.pass_tree;
    const self = m.passSelf(null);
    const runs = m.passRuns();
    const out: PassRow[] = [];
    for (let n = 0; n < tree.parent.length; n++) {
      if (tree.parent[n] < 0) continue; // the pass lists themselves
      const byUnit = m.passByUnit(n);
      if (byUnit.size === 0 && !runs.get(n)) continue;
      const within: string[] = [];
      for (let at = tree.parent[n]; at >= 0; at = tree.parent[at]) within.unshift(m.passName(at));
      out.push({
        node: n,
        name: m.passName(n),
        parent: within[within.length - 1],
        within: within.join(" / "),
        self: self.get(n) ?? 0,
        inclusive: [...byUnit.values()].reduce((a, b) => a + b, 0),
        runs: runs.get(n) ?? 0,
      });
    }
    return out;
  }, [m]);
  return (
    <div className="page">
      <PageHead title="Passes" />
      <Table<PassRow>
        inUrl
        rows={rows}
        rowKey={(r) => r.node}
        href={(r) => href.pass(r.node)}
        noun="passes"
        sort="self"
        search={(r) => r.name + " " + r.within}
        columns={[
          { id: "name", label: "Pass", value: (r) => r.name, render: (r) => <span className="mono" title={r.within + " / " + r.name}><Name parts={["", r.name, ` in ${r.parent}`]} /></span> },
          { id: "self", label: "Itself", num: true, bar: true, tone: "pass", title: "The pass alone, summed over units; without garbage collection", value: (r) => r.self, render: (r) => dur(r.self) },
          { id: "incl", label: "With nested", num: true, title: "With the passes nested in it, summed over units; without garbage collection", value: (r) => r.inclusive, render: (r) => dur(r.inclusive) },
          { id: "runs", label: "Runs", num: true, title: "Times it ran, over all units (once per function for most passes)", value: (r) => r.runs },
        ]}
      />
    </div>
  );
}
