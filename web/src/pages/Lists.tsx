// SPDX-License-Identifier: Apache-2.0
//
// Every item of a kind, in one table.

import { useMemo } from "react";
import { timeOfFn, timeWithRequests, type FnEntry, type HeaderEntry, type Model, type TemplateEntry } from "../data/model";
import { abbreviate, bytes, dur, estimate, functionParts, headerTime, pathParts, pct, plural } from "../format";
import { href } from "../route";
import { Table } from "../components/Table";
import { Name, PageHead } from "../components/ui";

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
  return (
    <div className="page">
      <PageHead title="Units" />
      <Table<number>
        rows={m.units}
        rowKey={(u) => u}
        href={href.unit}
        noun="units"
        sort="wall"
        search={(u) => m.unitName(u)}
        columns={[
          { id: "name", label: "Unit", value: (u) => m.unitName(u), render: (u) => <UnitName m={m} u={u} /> },
          { id: "wall", label: "Wall", num: true, bar: true, title: "From the start to the end of the compiler run", value: (u) => m.wall(u), render: (u) => dur(m.wall(u)) },
          { id: "share", label: "Of the build", num: true, title: "The build's wall time divided among the compilers running at each instant", value: (u) => U.share_ns[u], render: (u) => pct(U.share_ns[u], m.view.build.wall_ns) },
          { id: "rss", label: "Peak memory", num: true, title: "Peak RSS", value: (u) => U.peak_rss_bytes[u], render: (u) => bytes(U.peak_rss_bytes[u]) },
        ]}
      />
    </div>
  );
}

const unitsOfFn = (f: FnEntry) => Math.max(f.units.size, f.bodies?.units ?? 0);

export function FunctionsPage({ m }: { m: Model }) {
  // What is of no function that some unit optimizes: it is in no row.
  const rest = useMemo(() => {
    const all = m.groups.reduce((a, g) => a + g.total + g.frontEnd, 0);
    return all - m.fns.reduce((a, f) => a + timeOfFn(f), 0);
  }, [m]);
  return (
    <div className="page">
      <PageHead title="Functions" />
      <Table<FnEntry>
        rows={m.fns}
        rowKey={(f) => f.key}
        href={(f) => href.fn(f.key)}
        noun="functions"
        sort="with"
        search={(f) => m.str(f.name)}
        columns={[
          { id: "name", label: "Function", value: (f) => m.str(f.name), render: (f) => <span className="mono" title={m.str(f.name)}><Name parts={functionParts(m.str(f.name))} /></span> },
          {
            id: "with", label: "With what it requests", num: true, bar: true,
            title:
              "Its own time (the front end's in its body, blue; optimization, orange) and that of the instances it requests first (hatched, estimated from samples), summed over units. " +
              "An instance is in the time of each function that requests it first in some unit, as well as in its own: rows overlap, and it is not what leaving one out would save",
            value: (f) => timeWithRequests(m, f),
            parts: (f) => [
              { value: timeOfFn(f) - f.total, tone: "front" },
              { value: m.requested(f.key)?.ns ?? 0, tone: "front", hatched: true },
              { value: f.total, tone: "back" },
            ],
            render: (f) => {
              const r = m.requested(f.key);
              const all = timeWithRequests(m, f);
              return r && r.estimated * 2 > all ? estimate(all, r.samples) : dur(all);
            },
          },
          {
            id: "itself", label: "Itself", num: true,
            title: "The front end's time in its body and optimization, summed over units; measured, and rows do not overlap",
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
    </div>
  );
}

export const TEMPLATE_KINDS = ["function template", "class template", "template", "variable template"];

export function TemplatesPage({ m }: { m: Model }) {
  const T = m.view.templates;
  return (
    <div className="page">
      <PageHead title="Templates" />
      <Table<TemplateEntry>
        rows={m.templates}
        rowKey={(t) => t.name}
        href={(t) => href.template(t.name)}
        noun="templates"
        sort="front"
        search={(t) => m.str(t.name)}
        columns={[
          { id: "name", label: "Template", value: (t) => m.str(t.name), render: (t) => <span className="mono" title={m.str(t.name)}><Name parts={functionParts(abbreviate(m.str(t.name)))} /></span> },
          {
            id: "front", label: "With what it requests", num: true, bar: true, tone: "front", overlaps: true,
            title: "The front end's time processing its instances and all they request (what they need others for), estimated from samples, summed over units; templates request the same others",
            value: (t) => t.front, render: (t) => estimate(t.front, t.samples),
          },
          {
            id: "own", label: "Itself", num: true,
            title: "The same for its instances alone, without what they request; rows do not overlap",
            // Of so many of its samples as its time is of the whole.
            value: (t) => t.own, render: (t) => estimate(t.own, (t.samples * t.own) / Math.max(t.front, 1)),
          },
          { id: "instances", label: "Instances", num: true, title: "Distinct instances (with which arguments) that units instantiate; – when it is only matched", value: (t) => t.instances, render: (t) => t.instances || "–" },
          { id: "units", label: "Units", num: true, title: "Units that instantiate it; – when it is only matched", value: (t) => t.units, render: (t) => t.units || "–" },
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
  return (
    <div className="page">
      <PageHead title="Headers" />
      <Table<HeaderEntry>
        rows={m.headers}
        rowKey={(h) => h.file}
        href={(h) => href.header(h.file)}
        noun="headers"
        sort="below"
        search={(h) => m.str(h.file)}
        columns={[
          { id: "name", label: "Header", value: (h) => m.str(h.file), render: (h) => <span className="mono" title={m.str(h.file)}><Name parts={pathParts(m.fileName(h.file))} /></span> },
          { id: "below", label: "With includes", num: true, bar: true, title: "The front end's time for the header and all it includes: reading them, their functions' bodies, what they declare and what their lines request; summed over units. Headers include the same files", value: (h) => h.total, overlaps: true, render: (h) => headerTime(h, "total") },
          { id: "own", label: "Itself", num: true, title: "The same for the header, without what it includes", value: (h) => h.own, render: (h) => headerTime(h, "own") },
          { id: "units", label: "Units", num: true, title: "Units whose includes lead to it", value: (h) => h.byUnit.size },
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
