// SPDX-License-Identifier: Apache-2.0
//
// Sections that pages of all units and of one show alike: the include map
// and GCC's own timers.

import { useEffect, useMemo, useState, type ReactNode } from "react";
import { BarTree, useTree } from "../components/BarTree";
import { node, withParents, type FlameNode } from "../data/flame";
import { IncludeMap } from "../components/IncludeMap";
import { Table } from "../components/Table";
import { FoldedSection, Section } from "../components/ui";
import { includeMapOf } from "../data/includeMap";
import { includeMap } from "../db/api";
import { bytes, dur, pct } from "../format";
import { useNamed } from "./hooks";

/** The include map of a run, or all (''), or of the paths through a file: undefined till it comes, null for none. */
function useIncludeMap(run: string, around?: string): ReturnType<typeof includeMapOf> | undefined {
  const [map, setMap] = useState<{ key: string; map: ReturnType<typeof includeMapOf> } | undefined>(undefined);
  const key = `${run} ${around ?? ""}`;
  useEffect(() => {
    let live = true;
    includeMap(run, around).then(
      (a) => live && setMap({ key, map: includeMapOf(a) }),
      () => live && setMap({ key, map: null }),
    );
    return () => {
      live = false;
    };
  }, [run, around, key]);
  return map?.key === key ? map.map : undefined;
}

/** The includes of the project's files, as a map: of all the report's runs (run ''), or of one, its source where one is. */
export function Includes({ run, title, source }: { run: string; title: string; source?: string }) {
  const map = useIncludeMap(run);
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
  const around = useIncludeMap("", file);
  if (around === null) return null;
  const at = around ? around.ids.indexOf(file) : -1;
  return (
    <Section title="Includes around it">
      {around ? <IncludeMap key={file} m={around.files} graph={around.map} focus={at >= 0 ? at : undefined} /> : <div className="splash loading muted">Loading…</div>}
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
