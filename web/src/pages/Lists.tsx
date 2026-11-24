// SPDX-License-Identifier: Apache-2.0
//
// Every item of a kind, in one table.

import { useMemo } from "react";
import type { GroupEntry, HeaderEntry, Model } from "../data/model";
import { abbreviate, basename, bytes, dur, pct, size } from "../format";
import { href } from "../route";
import { Table } from "../components/Table";
import { PageHead } from "../components/ui";

export function UnitName({ m, u }: { m: Model; u: number }) {
  return (
    <span className="mono" title={m.unitName(u)}>
      {m.unitName(u)}
      {m.view.units.errors[u] && <span className="err"> (errors)</span>}
    </span>
  );
}

export function GroupName({ m, g }: { m: Model; g: GroupEntry }) {
  return (
    <span className="mono" title={m.str(g.group)}>
      {g.isTemplate && <span className="tag" title="Template: its instances are grouped">template</span>}
      {abbreviate(m.str(g.group))}
    </span>
  );
}

export function UnitsPage({ m }: { m: Model }) {
  const U = m.view.units;
  const b = m.view.build;
  return (
    <div className="page">
      <PageHead title="Units" />
      <p className="lead">Each compiler run of the build: one source file compiled once.</p>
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
          {
            id: "share", label: "Share of build", num: true, width: "120px",
            title: "The build's wall time divided among the compilers running at each instant",
            value: (u) => U.share_ns[u], render: (u) => pct(U.share_ns[u], b.wall_ns),
          },
          { id: "cpu", label: "CPU", num: true, title: "User and system time", value: (u) => U.cpu_ns[u], render: (u) => dur(U.cpu_ns[u]) },
          { id: "rss", label: "Peak memory", num: true, width: "130px", title: "Peak RSS", value: (u) => U.peak_rss_bytes[u], render: (u) => bytes(U.peak_rss_bytes[u]) },
        ]}
      />
    </div>
  );
}

export function FunctionsPage({ m }: { m: Model }) {
  return (
    <div className="page">
      <PageHead title="Functions and templates" />
      <p className="lead">
        Time GCC spent optimizing each function, summed over units. A template groups its instances. When several units optimize the same
        function, the time beyond doing it once is shown as repeated.
      </p>
      <Table<GroupEntry>
        rows={m.groups}
        rowKey={(g) => g.group}
        href={(g) => href.group(g.group)}
        noun="functions and templates"
        sort="time"
        search={(g) => m.str(g.group)}
        columns={[
          { id: "name", label: "Function or template", value: (g) => m.str(g.group), render: (g) => <GroupName m={m} g={g} /> },
          { id: "time", label: "Optimization", num: true, bar: true, title: "Optimization time, summed over units", value: (g) => g.total, render: (g) => dur(g.total) },
          { id: "rep", label: "Repeated", num: true, title: "Time beyond optimizing each function once", value: (g) => g.repeated, render: (g) => (g.repeated ? dur(g.repeated) : "–") },
          { id: "units", label: "Units", num: true, width: "70px", title: "Units optimizing it", value: (g) => g.units.size },
          { id: "file", label: "Defined in", width: "minmax(0, 0.3fr)", value: (g) => m.str(g.file), render: (g) => <span className="muted" title={m.str(g.file)}>{basename(m.str(g.file))}</span> },
        ]}
      />
    </div>
  );
}

export function HeadersPage({ m }: { m: Model }) {
  const measured = m.view.include_costs.length > 0;
  return (
    <div className="page">
      <PageHead title="Headers" />
      <p className="lead">
        Headers the project includes directly, with the time spent preprocessing what is below them: the header and all it includes, also what
        was already read, summed over units. The solid part is the header itself; the hatched part is the files it includes, which other
        headers may include too: rows overlap, and it is not what leaving a header out would save.
      </p>
      <Table<HeaderEntry>
        rows={m.headers}
        rowKey={(h) => h.file}
        href={(h) => href.header(h.file)}
        noun="headers"
        sort="below"
        search={(h) => m.str(h.file)}
        columns={[
          { id: "name", label: "Header", value: (h) => m.str(h.file), render: (h) => <span className="mono" title={m.str(h.file)}>{m.str(h.file)}</span> },
          { id: "below", label: "Below it", num: true, bar: true, title: "The header and all it includes, summed over units", value: (h) => m.below(h.file)?.total ?? 0, own: (h) => m.below(h.file)?.own ?? 0, render: (h) => dur(m.below(h.file)?.total ?? 0) },
          { id: "own", label: "Itself", num: true, title: "The header alone, without what it includes, summed over units", value: (h) => m.below(h.file)?.own ?? 0, render: (h) => dur(m.below(h.file)?.own ?? 0) },
          { id: "units", label: "Units", num: true, width: "70px", title: "Units whose includes lead to it", value: (h) => m.below(h.file)?.units ?? h.units.size },
          ...(measured
            ? [{
                id: "alone", label: "Alone", num: true, title: "Compile time of the header on its own (gnumonic headers)",
                value: (h: HeaderEntry) => h.cost?.standalone_ns ?? 0,
                render: (h: HeaderEntry) => (h.cost?.standalone_ns != null ? dur(h.cost.standalone_ns) : ""),
              }]
            : []),
          { id: "size", label: "Size", num: true, width: "80px", value: (h) => h.bytes ?? 0, render: (h) => (h.bytes != null ? size(h.bytes) : "") },
        ]}
      />
    </div>
  );
}

interface PassRow {
  node: number;
  name: string;
  within: string;
  self: number;
  inclusive: number;
  units: number;
  runs: number;
}

export function PassesPage({ m }: { m: Model }) {
  const rows = useMemo(() => {
    const tree = m.view.pass_tree;
    if (!tree) return [];
    const self = m.passSelf(null);
    const runs = m.passRuns();
    const name = (n: number) => m.str(tree.name[n]) + (tree.occurrence[n] > 1 ? ` #${tree.occurrence[n]}` : "");
    const out: PassRow[] = [];
    for (let n = 0; n < tree.parent.length; n++) {
      if (tree.parent[n] < 0) continue; // the pass lists themselves
      const byUnit = m.passByUnit(n);
      if (byUnit.size === 0 && !runs.get(n)) continue;
      const within: string[] = [];
      for (let at = tree.parent[n]; at >= 0; at = tree.parent[at]) within.unshift(name(at));
      out.push({
        node: n,
        name: name(n),
        within: within.join(" › "),
        self: self.get(n) ?? 0,
        inclusive: [...byUnit.values()].reduce((a, b) => a + b, 0),
        units: byUnit.size,
        runs: runs.get(n) ?? 0,
      });
    }
    return out;
  }, [m]);
  return (
    <div className="page">
      <PageHead title="Passes" />
      <p className="lead">
        Each pass of GCC's pipeline where it runs (a pass can run at several places), with the time it took summed over units. Self: the pass alone;
        including nested: with the passes nested in it. Garbage collection is in neither.
      </p>
      {rows.length === 0 ? (
        <p>Not recorded in this session.</p>
      ) : (
        <Table<PassRow>
          rows={rows}
          rowKey={(r) => r.node}
          href={(r) => href.pass(r.node)}
          noun="passes"
          sort="self"
          search={(r) => r.name + " " + r.within}
          columns={[
            { id: "name", label: "Pass", width: "minmax(0, 0.6fr)", value: (r) => r.name, render: (r) => <span className="mono">{r.name}</span> },
            { id: "within", label: "Within", value: (r) => r.within, render: (r) => <span className="mono muted" title={r.within}>{r.within}</span> },
            { id: "self", label: "Self", num: true, bar: true, title: "The pass alone, summed over units", value: (r) => r.self, render: (r) => dur(r.self) },
            { id: "incl", label: "Including nested", num: true, width: "140px", title: "With the passes nested in it, summed over units", value: (r) => r.inclusive, render: (r) => dur(r.inclusive) },
            { id: "units", label: "Units", num: true, width: "70px", value: (r) => r.units },
            { id: "runs", label: "Runs", num: true, width: "90px", title: "Times it ran, over all units (once per function for most passes)", value: (r) => r.runs },
          ]}
        />
      )}
    </div>
  );
}
