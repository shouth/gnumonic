// SPDX-License-Identifier: Apache-2.0
//
// Sections that pages of all units and of one show alike: the include map
// and GCC's own timers.

import { useMemo } from "react";
import { IncludeMap } from "../components/IncludeMap";
import { Table } from "../components/Table";
import { FoldedSection, Section } from "../components/ui";
import { includeMapOf, type EdgeRow, type EdgeRunRow, type MapFileRow } from "../data/includeMap";
import { bytes, dur, pct } from "../format";
import { useNamed } from "./hooks";

/** The includes of the project's files, as a map: of all the report's runs (run ''), or of one, its source where one is. */
export function Includes({ run, title, source }: { run: string; title: string; source?: string }) {
  const edges = useNamed<EdgeRow>("include_edges", { run });
  const runs = useNamed<EdgeRunRow>("include_edge_runs", { run });
  const files = useNamed<MapFileRow>("include_files", { run });
  const map = useMemo(() => (edges && runs && files ? includeMapOf(edges, runs, files) : undefined), [edges, runs, files]);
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
