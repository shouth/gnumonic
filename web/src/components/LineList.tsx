// SPDX-License-Identifier: Apache-2.0
//
// The lines of a file the report tells of, in a list beside its code: by line,
// or by time to compare them; choosing one goes to it in the code.

import { useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { functionParts } from "../format";
import { CppName, Icon } from "./ui";

/** A line the report tells of. */
export interface ListedLine {
  line: number;
  kind: "body" | "requests" | "include";
  label: string;
  /** Said after it (what an #include read). */
  gloss?: string;
  front: number;
  back: number;
  /** The front end's time is mostly estimated from samples. */
  estimated: boolean;
  time: string;
}

const KIND_TITLES: Record<ListedLine["kind"], string> = {
  body: "A function whose body starts here: the front end in its body and optimizing it",
  requests: "What this line requests first: the front end's time for it, and optimizing the functions among it",
  include: "An #include: whether it read the file",
};

const ROW = 28;

export function LineList({ rows, line, onPick }: { rows: ListedLine[]; line: number | null; onPick: (line: number) => void }) {
  const [byTime, setByTime] = useState(false);
  const sorted = useMemo(
    () => [...rows].sort(byTime ? (a, b) => b.front + b.back - (a.front + a.back) || a.line - b.line : (a, b) => a.line - b.line),
    [rows, byTime],
  );
  const lineWidth = `${String(rows.reduce((max, r) => Math.max(max, r.line), 0)).length}ch`;
  const most = Math.max(1, ...rows.map((r) => r.front + r.back));
  const scroller = useRef<HTMLDivElement>(null);
  const virt = useVirtualizer({ count: sorted.length, getScrollElement: () => scroller.current, estimateSize: () => ROW, overscan: 12 });
  return (
    <div className="line-list">
      <div className="ll-inner">
      <div className="ll-head">
        <span className="ll-count">{sorted.length.toLocaleString("en-US")} lines</span>
        <nav className="modes" aria-label="Order the lines by">
          <button className={byTime ? undefined : "active"} onClick={() => setByTime(false)}>Line</button>
          <button className={byTime ? "active" : undefined} onClick={() => setByTime(true)}>Time</button>
        </nav>
      </div>
      <div className="ll-rows" ref={scroller}>
        <div style={{ height: virt.getTotalSize(), position: "relative" }}>
          {virt.getVirtualItems().map((v) => {
            const r = sorted[v.index];
            const total = r.front + r.back;
            return (
              <button
                key={v.key}
                className={"ll-row" + (r.line === line ? " chosen" : "")}
                style={{ transform: `translateY(${v.start}px)`, height: ROW }}
                onClick={() => onPick(r.line)}
                title={[`line ${r.line}`, r.label, r.gloss, r.time].filter(Boolean).join("\n")}
              >
                <span className={"ll-kind " + r.kind} title={KIND_TITLES[r.kind]}>
                  <Icon name={r.kind} />
                </span>
                <span className="ll-line" style={{ width: lineWidth }}>{r.line}</span>
                <span className={"ll-label mono" + (r.kind === "requests" ? " quoted" : "")}>
                  {r.kind === "body" ? <CppName parts={functionParts(r.label)} /> : r.label}
                  {r.gloss && <span className="muted"> {r.gloss}</span>}
                </span>
                {total > 0 && (
                  <span className="ll-time">
                    <span className="ll-bar">
                      <span className={"tone-front" + (r.estimated ? " hatched" : "")} style={{ width: `${(100 * r.front) / most}%` }} />
                      <span className="tone-back" style={{ width: `${(100 * r.back) / most}%` }} />
                    </span>
                    <span className="ll-value">{r.time}</span>
                  </span>
                )}
              </button>
            );
          })}
        </div>
      </div>
      </div>
    </div>
  );
}
