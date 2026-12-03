// SPDX-License-Identifier: Apache-2.0
//
// Sections that pages of all units and of one show alike: the include map
// and GCC's own timers.

import { useMemo, type ReactNode } from "react";
import { BarTree, useTree, useTreesQuiet } from "../components/BarTree";
import { node, withParents, type FlameNode } from "../data/flame";
import { IncludeMap } from "../components/IncludeMap";
import { Table } from "../components/Table";
import { FoldedSection, Section } from "../components/ui";
import { includeMapOf, mapAround, type EdgeRow, type EdgeRunRow, type MapFileRow } from "../data/includeMap";
import { bytes, dur, pct } from "../format";
import { useNamed } from "./hooks";

/** The includes of the project's files, as a map: of all the report's runs (run ''), or of one, its source where one is. */
export function Includes({ run, title, source }: { run: string; title: string; source?: string }) {
  const edges = useNamed<EdgeRow>("include_edges", { run });
  const runs = useNamed<EdgeRunRow>("include_edge_runs", { run });
  const files = useNamed<MapFileRow>("include_files", { run });
  // Laid out once the chart of time above has what it shows: laying it out holds the page a moment.
  const ready = useTreesQuiet();
  const map = useMemo(() => (ready && edges && runs && files ? includeMapOf(edges, runs, files) : undefined), [ready, edges, runs, files]);
  if (map === null) return null;
  const focus = map && source !== undefined ? map.ids.indexOf(source) : -1;
  return (
    <Section title={title}>
      {map ? (
        <IncludeMap key={run} m={map.files} graph={map.map} focus={focus >= 0 ? focus : undefined} single={run !== ""} />
      ) : (
        <div className="splash loading muted">Loading…</div>
      )}
    </Section>
  );
}

/** The includes that lead to a file and that it leads to, of all the report's runs; null where it has none. */
export function IncludesAround({ file }: { file: string }) {
  const run = "";
  const edges = useNamed<EdgeRow>("include_edges", { run });
  const runs = useNamed<EdgeRunRow>("include_edge_runs", { run });
  const files = useNamed<MapFileRow>("include_files", { run });
  const around = useMemo(() => {
    if (!edges || !runs || !files) return undefined;
    const all = includeMapOf(edges, runs, files);
    const at = all ? all.ids.indexOf(file) : -1;
    const map = all && at >= 0 ? mapAround(all.map, at) : null;
    return map ? { map, files: all!.files, at } : null;
  }, [edges, runs, files, file]);
  if (around === null) return null;
  return (
    <Section title="Includes around it">
      {around ? <IncludeMap key={file} m={around.files} graph={around.map} focus={around.at} /> : <div className="splash loading muted">Loading…</div>}
    </Section>
  );
}

/** A unit's part of something, with its parts in the front end and optimization. */
export interface UnitShare {
  run: string;
  name: string;
  front_ns: number;
  back_ns: number;
}

/** What each unit takes of something, the largest first, as bars; each leads to its unit's page. */
export function UnitShares({ rows, label, facts }: { rows: UnitShare[]; label: string; facts: ReactNode }) {
  const root = useMemo(() => {
    const children = rows
      .filter((r) => r.front_ns + r.back_ns > 0)
      .map((r) => {
        const n = node(r.name, "unit", r.front_ns + r.back_ns);
        n.parts = [
          { value: r.front_ns, tone: "front" },
          { value: r.back_ns, tone: "back" },
        ];
        n.link = `#/units/${r.run}`;
        return n;
      });
    return withParents(node(label, "root", children.reduce((a, c) => a + c.value, 0), undefined, children));
  }, [rows, label]);
  const tree = useTree(root);
  return <BarTree tree={tree} linkOf={(n: FlameNode) => n.link} facts={facts} />;
}

/** GCC's timers (-ftime-report), of all the report's runs (run '') or of one. */
export function Timers({ run, total }: { run: string; total: number }) {
  const timevars = useNamed<{ name: string; wall_ns: number; ggc_bytes: number }>("timevars", { run });
  if (!timevars || timevars.length === 0) return null;
  return (
    <FoldedSection title="GCC's own timers">
      <Table
        rows={timevars}
        rowKey={(t) => t.name}
        noun="timers"
        sort="time"
        limit={15}
        search={(t) => t.name}
        columns={[
          { id: "name", label: "Timer", value: (t) => t.name, render: (t) => <span className="mono">{t.name}</span> },
          { id: "time", label: "Wall", num: true, bar: true, tone: "timer", overlaps: true, title: "As GCC reported it with -ftime-report; timers overlap", value: (t) => t.wall_ns, render: (t) => dur(t.wall_ns) },
          { id: "share", label: "Of compile", num: true, value: (t) => t.wall_ns, render: (t) => pct(t.wall_ns, total) },
          { id: "memory", label: "Allocated", num: true, title: "What GCC allocated in its collected heap (GGC) under it", value: (t) => t.ggc_bytes, render: (t) => (t.ggc_bytes ? bytes(t.ggc_bytes) : "–") },
        ]}
      />
    </FoldedSection>
  );
}
