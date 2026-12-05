// SPDX-License-Identifier: Apache-2.0
//
// A flame chart: each block is a piece of measured time, under the block it
// is part of; width is time. Clicking a block selects it.

import { useEffect, useMemo, useState } from "react";
import type { FlameNode } from "../data/flame";
import { dur, estimate, pct, plural } from "../format";
import { Tooltip, usePointer, useWidth } from "./hooks";
import { HScrollbar, useHZoom, VScrollbar, ZoomButtons } from "./hzoom";

interface Props {
  root: FlameNode;
  selected: FlameNode;
  onSelect: (n: FlameNode) => void;
  hovered: FlameNode | null;
  onHover: (n: FlameNode | null) => void;
  /** Changes when blocks came below the root since. */
  version?: number;
}

const ROW = 20;
/** The chart's height at most, on every page: as tall as most units' trees are drawn whole. */
const ROOM = 15 * ROW;
const CHAR = 6.6;

export function Flame({ root, selected, onSelect, hovered, onHover, version = 0 }: Props) {
  const [box, width] = useWidth(800);
  const pointer = usePointer<FlameNode>(box);
  // How far down the blocks are moved, where zooming shows more than there is room for.
  const [top, setTop] = useState(0);
  // Down to a millisecond across.
  const z = useHZoom(box, width, Math.min(1e5, Math.max(1, root.w / 1e6)), root, (dy) => setTop((t) => t - dy));

  // How deep the blocks go, all of them: the blocks can be moved up as far as that, with a drag or the bar at the right.
  const all = useMemo(() => {
    let deepest = 0;
    const walk = (n: FlameNode) => {
      deepest = Math.max(deepest, n.depth);
      n.children.forEach(walk);
    };
    walk(root);
    return (deepest + 1) * ROW;
  }, [root, version]);
  // Of a shallower tree, as tall as it: at any zoom all the same.
  const height = Math.min(ROOM, all);
  // Most blocks are too narrow to be drawn, and there can be many of them.
  const wide = useMemo(() => {
    const part = (t: number) => (t - root.x) / Math.max(root.w, 1);
    const wide: { n: FlameNode; x0: number; x1: number }[] = [];
    const walk = (n: FlameNode) => {
      let x0 = z.x(part(n.x));
      let x1 = z.x(part(n.x + n.w));
      if (x1 <= 0 || x0 >= width || x1 - x0 < 0.5) return;
      x0 = Math.max(x0, 0);
      x1 = Math.min(x1, width);
      // A list is no block: its items are in its place.
      if (n.kind !== "list") wide.push({ n, x0, x1 });
      n.children.forEach(walk);
    };
    walk(root);
    return wide;
  }, [root, width, z.view, version]);
  const most = Math.max(0, all - height);
  const shownTop = Math.min(Math.max(0, top), most);
  // Kept within what there is, as zooming changes it.
  useEffect(() => {
    if (top !== shownTop) setTop(shownTop);
  }, [top, shownTop]);

  // With a block selected, everything but it, what it is made of and what it
  // is part of fades; the selected and hovered blocks are drawn last, on top.
  const focused = selected !== root;
  const related = (n: FlameNode) => {
    for (let a: FlameNode | undefined = n; a; a = a.parent) if (a === selected) return true;
    for (let a: FlameNode | undefined = selected.parent; a; a = a.parent) if (a === n) return true;
    return false;
  };
  const rank = (n: FlameNode) => (n === hovered ? 2 : n === selected && focused ? 1 : 0);
  const blocks = [...wide].sort((a, b) => rank(a.n) - rank(b.n));

  return (
    <div
      className="flame"
      ref={box}
      onMouseLeave={() => {
        pointer.leave();
        onHover(null);
      }}
    >
      <svg width={width} height={height} role="img" aria-label="Flame chart of measured time">
        <defs>
          <pattern id="fl-hatch" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
            <rect width="6" height="6" className="fl-rest-bg" />
            <line x1="0" y1="0" x2="0" y2="6" className="fl-rest-line" />
          </pattern>
        </defs>
        {blocks.map(({ n, x0, x1 }, i) => {
          const w = x1 - x0;
          const chars = Math.floor((w - 8) / CHAR);
          const text = chars >= 3 ? shorten(n, chars) : "";
          return (
            <g
              key={i}
              className={
                "fl-block " +
                colorClass(n) +
                (focused && n === selected ? " sel" : "") +
                (focused && !related(n) ? " dim" : "") +
                (n === hovered ? " hov" : "") +
                (n.summed ? " summed" : "")
              }
              onClick={() => onSelect(n)}
              onMouseMove={(e) => pointer.point(e, n)}
              onMouseEnter={() => onHover(n)}
            >
              <rect x={x0} y={n.depth * ROW - shownTop} width={Math.max(w - 1, 0.5)} height={ROW - 1} fill={n.kind === "rest" ? "url(#fl-hatch)" : undefined} />
              {/* Of parsing and optimization together: optimization's part in its color, on the right. */}
              {n.parts && n.kind !== "rest" && (() => {
                const optimization = n.parts.find((q) => q.tone === "optimization")?.value ?? 0;
                const bw = n.value > 0 ? ((w - 1) * optimization) / n.value : 0;
                return bw >= 0.5 && <rect x={x0 + w - 1 - bw} y={n.depth * ROW - shownTop} width={bw} height={ROW - 1} style={{ fill: `var(--fl-c${hash(n.label) % 3})` }} />;
              })()}
              {text && (
                <text x={x0 + 4} y={n.depth * ROW - shownTop + 14}>
                  {text}
                </text>
              )}
            </g>
          );
        })}
      </svg>
      <VScrollbar top={shownTop} room={height} all={all} go={setTop} />
      <ZoomButtons z={z} onWhole={() => setTop(0)} />
      <HScrollbar z={z} />
      {pointer.at && (
        <Tooltip at={pointer.at} width={width} title={pointer.at.of.label}>
          {pointer.at.of.title && <div className="muted">{pointer.at.of.title}</div>}
          <div>
            {pointer.at.of.samples === undefined ? dur(pointer.at.of.value) : estimate(pointer.at.of.value, pointer.at.of.samples)}
            {pointer.at.of.parent && <span className="muted"> · {pct(pointer.at.of.value, pointer.at.of.parent.value)} of {pointer.at.of.parent.label}</span>}
            {unitsOf(pointer.at.of) && <span className="muted"> · in {unitsOf(pointer.at.of)}</span>}
          </div>
        </Tooltip>
      )}
    </div>
  );
}

/** The units a block's value is the sum of. */
export function unitsOf(n: FlameNode): string | undefined {
  return n.unitCount === undefined ? undefined : plural(n.unitCount, "unit");
}

/** A label cut to fit: files keep their end, where their name is. */
function shorten(n: FlameNode, chars: number): string {
  if (n.label.length <= chars) return n.label;
  if (n.kind !== "header") return n.label.slice(0, chars - 1) + "…";
  const name = n.label.slice(n.label.lastIndexOf("/") + 1);
  return name.length > chars ? name.slice(0, chars - 1) + "…" : "…" + n.label.slice(-(chars - 1));
}

function hash(s: string): number {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0;
  return Math.abs(h);
}

/** The phase a block is in. */
function phaseOf(n: FlameNode): string | number | undefined {
  let a = n.parent;
  while (a && a.kind !== "phase") a = a.parent;
  return a?.ref;
}

/** Whether a block is of optimization: the phase it is in. */
function inBack(n: FlameNode): boolean {
  return phaseOf(n) === "optimization";
}

/** The color of a block, shared with the bars of the table. */
export function colorClass(n: FlameNode): string {
  switch (n.kind) {
    case "root": return "fl-root";
    case "rest": return "fl-rest";
    case "phase": return n.ref === "preprocessing" ? "fl-pre" : n.ref === "parsing" ? "fl-parse" : n.ref === "optimization" ? "fl-optimization" : "fl-other";
    // That of the phase it is in.
    case "part":
    case "list": return inBack(n) ? "fl-optimization" : phaseOf(n) === "preprocessing" ? "fl-pre" : "fl-parse";
    case "whole": return "fl-optimization";
    case "header": return (inBack(n) ? "fl-c" : phaseOf(n) === "preprocessing" ? "fl-r" : "fl-h") + (hash(n.label) % 3);
    case "group":
    case "fn": return (n.parts ? "fl-h" : "fl-c") + (hash(n.label) % 3);
    case "request":
    case "place": return (inBack(n) && !n.parts ? "fl-c" : "fl-h") + (hash(n.label) % 3);
    // A unit's share of what is above it is of that one's color; only on its own is it a unit as a whole.
    case "source":
    case "unit": {
      const above = n.parent && n.parent.parent ? colorClass(n.parent) : "";
      const family = { "fl-pre": "fl-r", "fl-parse": "fl-h", "fl-optimization": "fl-c" }[above] ?? above.match(/^(fl-[rhcp])\d$/)?.[1];
      return family ? family + (hash(n.label) % 3) : "fl-unit";
    }
    case "pass": return "fl-p" + (hash(n.label) % 3);
    case "omitted": return "fl-omit";
    case "gc": return "fl-gc";
  }
}
