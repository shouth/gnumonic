// SPDX-License-Identifier: Apache-2.0
//
// A flame chart: each block is a piece of measured time, under the block it
// is part of; width is time. Clicking a block selects it.

import { useEffect, useRef, useState } from "react";
import type { FlameNode } from "../data/flame";
import { dur, pct } from "../format";

interface Props {
  root: FlameNode;
  selected: FlameNode;
  onSelect: (n: FlameNode) => void;
  hovered?: FlameNode | null;
  onHover?: (n: FlameNode | null) => void;
}

const ROW = 20;
const CHAR = 6.6;

export function Flame({ root, selected, onSelect, hovered, onHover }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);
  const [hover, setHover] = useState<{ n: FlameNode; x: number; y: number } | null>(null);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const k = width / Math.max(root.w, 1);

  const blocks: { n: FlameNode; x0: number; x1: number }[] = [];
  let maxDepth = 0;
  const walk = (n: FlameNode) => {
    let x0 = (n.x - root.x) * k;
    let x1 = x0 + n.w * k;
    if (x1 <= 0 || x0 >= width || x1 - x0 < 0.5) return;
    x0 = Math.max(x0, 0);
    x1 = Math.min(x1, width);
    blocks.push({ n, x0, x1 });
    maxDepth = Math.max(maxDepth, n.depth);
    n.children.forEach(walk);
  };
  walk(root);
  const height = (maxDepth + 1) * ROW;

  // With a block selected, everything but it, what it is made of and what it
  // is part of fades; the selected and hovered blocks are drawn last, on top.
  const focused = selected !== root;
  const related = (n: FlameNode) => {
    for (let a: FlameNode | undefined = n; a; a = a.parent) if (a === selected) return true;
    for (let a: FlameNode | undefined = selected.parent; a; a = a.parent) if (a === n) return true;
    return false;
  };
  const rank = (n: FlameNode) => (n === hovered ? 2 : n === selected && focused ? 1 : 0);
  blocks.sort((a, b) => rank(a.n) - rank(b.n));

  return (
    <div
      className="flame"
      ref={box}
      onMouseLeave={() => {
        setHover(null);
        onHover?.(null);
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
              onMouseMove={(e) => {
                const r = box.current!.getBoundingClientRect();
                setHover({ n, x: e.clientX - r.left, y: e.clientY - r.top });
              }}
              onMouseEnter={() => onHover?.(n)}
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
      {hover && (
        <div className="tooltip" style={{ left: Math.min(hover.x + 12, width - 320), top: hover.y + 16 }}>
          <div className="mono strong">{hover.n.label}</div>
          {hover.n.title && <div className="muted">{hover.n.title}</div>}
          <div>
            {dur(hover.n.value)}
            {hover.n.parent && <span className="muted"> · {pct(hover.n.value, hover.n.parent.value)} of {hover.n.parent.label}</span>}
            {unitsOf(hover.n) && <span className="muted"> · in {unitsOf(hover.n)}</span>}
          </div>
        </div>
      )}
    </div>
  );
}

/** The units a block's value is the sum of. */
export function unitsOf(n: FlameNode): string | undefined {
  const count = n.unitCount ?? n.units?.size;
  return count === undefined ? undefined : `${count} unit${count === 1 ? "" : "s"}`;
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

/** The color of a block, shared with the bars of the table. */
export function colorClass(n: FlameNode): string {
  switch (n.kind) {
    case "root": return "fl-root";
    case "rest": return "fl-rest";
    case "phase": return n.ref === "frontend" ? "fl-front" : n.ref === "backend" ? "fl-back" : "fl-other";
    case "part": return n.ref === "whole" ? "fl-back" : "fl-front";
    case "header": return "fl-h" + (hash(n.label) % 3);
    case "group":
    case "fn": return "fl-c" + (hash(n.label) % 3);
    case "source":
    case "unit": return "fl-unit";
    case "pass": return "fl-p" + (hash(n.label) % 3);
    case "omitted": return "fl-omit";
    case "gc": return "fl-gc";
  }
}
