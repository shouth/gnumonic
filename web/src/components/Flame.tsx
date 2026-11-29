// SPDX-License-Identifier: Apache-2.0
//
// A flame chart: each block is a piece of measured time, under the block it
// is part of; width is time. Clicking a block selects it.

import { useMemo } from "react";
import type { FlameNode } from "../data/flame";
import { dur, estimate, pct, plural } from "../format";
import { Tooltip, usePointer, useWidth } from "./hooks";

interface Props {
  root: FlameNode;
  selected: FlameNode;
  onSelect: (n: FlameNode) => void;
  hovered: FlameNode | null;
  onHover: (n: FlameNode | null) => void;
}

const ROW = 20;
const CHAR = 6.6;

export function Flame({ root, selected, onSelect, hovered, onHover }: Props) {
  const [box, width] = useWidth(800);
  const pointer = usePointer<FlameNode>(box);

  // Most blocks are too narrow to be drawn, and there can be many of them.
  const { wide, height } = useMemo(() => {
    const k = width / Math.max(root.w, 1);
    const wide: { n: FlameNode; x0: number; x1: number }[] = [];
    let maxDepth = 0;
    const walk = (n: FlameNode) => {
      let x0 = (n.x - root.x) * k;
      let x1 = x0 + n.w * k;
      if (x1 <= 0 || x0 >= width || x1 - x0 < 0.5) return;
      x0 = Math.max(x0, 0);
      x1 = Math.min(x1, width);
      // A list is no block: its items are in its place.
      if (n.kind !== "list") wide.push({ n, x0, x1 });
      maxDepth = Math.max(maxDepth, n.depth);
      n.children.forEach(walk);
    };
    walk(root);
    return { wide, height: (maxDepth + 1) * ROW };
  }, [root, width]);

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
              <rect x={x0} y={n.depth * ROW} width={Math.max(w - 1, 0.5)} height={ROW - 1} fill={n.kind === "rest" ? "url(#fl-hatch)" : undefined} />
              {text && (
                <text x={x0 + 4} y={n.depth * ROW + 14}>
                  {text}
                </text>
              )}
            </g>
          );
        })}
      </svg>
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

/** Whether a block is of optimization: the phase it is in. */
function inBack(n: FlameNode): boolean {
  let a = n.parent;
  while (a && a.kind !== "phase") a = a.parent;
  return a?.ref === "backend";
}

/** The color of a block, shared with the bars of the table. */
export function colorClass(n: FlameNode): string {
  switch (n.kind) {
    case "root": return "fl-root";
    case "rest": return "fl-rest";
    case "phase": return n.ref === "frontend" ? "fl-front" : n.ref === "backend" ? "fl-back" : "fl-other";
    // That of the phase it is in.
    case "part":
    case "list": return inBack(n) ? "fl-back" : "fl-front";
    case "whole": return "fl-back";
    case "header": return (inBack(n) ? "fl-c" : "fl-h") + (hash(n.label) % 3);
    case "group":
    case "fn": return "fl-c" + (hash(n.label) % 3);
    case "request":
    case "place": return (inBack(n) ? "fl-c" : "fl-h") + (hash(n.label) % 3);
    case "source":
    case "unit": return "fl-unit";
    case "pass": return "fl-p" + (hash(n.label) % 3);
    case "omitted": return "fl-omit";
    case "gc": return "fl-gc";
  }
}
