// SPDX-License-Identifier: Apache-2.0
//
// Every item of a kind, in one table.

import { useMemo } from "react";
import { timeOf, type GroupEntry, type HeaderEntry, type Model } from "../data/model";
import { abbreviate, bytes, dur, functionParts, pathParts, pct } from "../format";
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

export function GroupName({ m, g }: { m: Model; g: GroupEntry }) {
  return (
    <span className="mono" title={m.str(g.group)}>
      <Name parts={functionParts(abbreviate(m.str(g.group)))} />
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

export function FunctionsPage({ m }: { m: Model }) {
  return (
    <div className="page">
      <PageHead title="Functions" />
      <Table<GroupEntry>
        rows={m.groups}
        rowKey={(g) => g.group}
        href={(g) => href.group(g.group)}
        noun="functions"
        sort="time"
        search={(g) => m.str(g.group)}
        columns={[
          { id: "name", label: "Function", value: (g) => m.str(g.group), render: (g) => <GroupName m={m} g={g} /> },
          {
            id: "time", label: "Time", num: true, bar: true,
            title: "The front end's time in its body (blue) and optimization (orange), summed over units; of a template, of its instances",
            value: timeOf,
            parts: (g) => [{ value: g.bodies?.ns ?? 0, tone: "front" }, { value: g.total, tone: "back" }],
            render: (g) => dur(timeOf(g)),
          },
          { id: "units", label: "Units", num: true, title: "Units with it", value: (g) => g.allUnits },
          { id: "several", label: "Several units", num: true, title: "The time of its functions that several units process", value: (g) => g.inSeveral, render: (g) => (g.inSeveral ? dur(g.inSeveral) : "–") },
        ]}
      />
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
          { id: "name", label: "Header", value: (h) => m.str(h.file), render: (h) => <span className="mono" title={m.str(h.file)}><Name parts={pathParts(m.str(h.file))} /></span> },
          { id: "below", label: "With includes", num: true, bar: true, title: "Preprocessing the header and all it includes, also what was already read, summed over units; headers include the same files", value: (h) => m.below(h.file)?.total ?? 0, overlaps: true, render: (h) => dur(m.below(h.file)?.total ?? 0) },
          { id: "units", label: "Units", num: true, title: "Units whose includes lead to it", value: (h) => m.below(h.file)?.units ?? h.units.size },
          { id: "own", label: "Itself", num: true, title: "Preprocessing the header, without what it includes, summed over units", value: (h) => m.below(h.file)?.own ?? 0, render: (h) => dur(m.below(h.file)?.own ?? 0) },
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
            { id: "name", label: "Pass", value: (r) => r.name, render: (r) => <span className="mono" title={r.within + " / " + r.name}><Name parts={["", r.name, ` in ${r.parent}`]} /></span> },
            { id: "self", label: "Itself", num: true, bar: true, tone: "pass", title: "The pass alone, summed over units; without garbage collection", value: (r) => r.self, render: (r) => dur(r.self) },
            { id: "incl", label: "With nested", num: true, title: "With the passes nested in it, summed over units; without garbage collection", value: (r) => r.inclusive, render: (r) => dur(r.inclusive) },
            { id: "runs", label: "Runs", num: true, title: "Times it ran, over all units (once per function for most passes)", value: (r) => r.runs },
          ]}
        />
      )}
    </div>
  );
}
