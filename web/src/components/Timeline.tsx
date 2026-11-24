// SPDX-License-Identifier: Apache-2.0
//
// Compiler processes over the build's wall time, one bar per process from its
// start to its end. Given a set of units, those are drawn in the accent color
// and the rest faintly. Clicking a bar opens the unit, or, given onSelect,
// selects it: the selected units stand out and the rest fade.

import { useEffect, useMemo, useRef, useState } from "react";
import type { Model, PerUnit } from "../data/model";
import { href } from "../route";
import { dur } from "../format";

interface Props {
  m: Model;
  /** Units to draw in the accent color, with a value shown on hover. */
  highlight?: { units: PerUnit; label: string };
  lane?: number;
  selected?: ReadonlySet<number> | null;
  onSelect?: (u: number) => void;
  hovered?: ReadonlySet<number> | null;
  onHover?: (u: number | null) => void;
}

const AXIS = 18;

export function Timeline({ m, highlight, lane = 12, selected = null, onSelect, hovered = null, onHover }: Props) {
  const U = m.view.units;
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);
  const [hover, setHover] = useState<{ u: number; x: number; y: number } | null>(null);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const { lanes, nLanes } = useMemo(() => {
    const order = [...m.units].sort((x, y) => U.start_ns[x] - U.start_ns[y]);
    const laneEnd: number[] = [];
    const lanes = new Array<number>(m.nUnits);
    for (const u of order) {
      let l = laneEnd.findIndex((end) => end <= U.start_ns[u]);
      if (l < 0) {
        l = laneEnd.length;
        laneEnd.push(0);
      }
      laneEnd[l] = U.end_ns[u];
      lanes[u] = l;
    }
    return { lanes, nLanes: laneEnd.length };
  }, [m]);

  const span = Math.max(m.view.build.wall_ns, ...U.end_ns, 1);
  const x = (t: number) => (t / span) * width;
  const H = nLanes * lane + AXIS;
  const step = niceStep(span / Math.max(2, Math.floor(width / 120)));
  const ticks: number[] = [];
  for (let t = 0; t <= span; t += step) ticks.push(t);

  // Highlighted, selected and hovered bars on top.
  const rank = (u: number) => (hovered?.has(u) ? 3 : selected?.has(u) ? 2 : highlight?.units.has(u) ? 1 : 0);
  const order = [...m.units].sort((a, b) => rank(a) - rank(b));

  return (
    <div
      className="timeline"
      ref={box}
      onMouseLeave={() => {
        setHover(null);
        onHover?.(null);
      }}
    >
      <svg width={width} height={H} role="img" aria-label="Compiler processes over the build">
        {ticks.map((t) => (
          <g key={t}>
            <line x1={x(t)} x2={x(t)} y1={0} y2={H - AXIS + 3} className="grid" />
            <text x={Math.min(x(t) + 3, width - 44)} y={H - 4} className="axis">
              {dur(t)}
            </text>
          </g>
        ))}
        {order.map((u) => {
          const on = selected ? selected.has(u) : !highlight || highlight.units.has(u);
          return (
            <rect
              key={u}
              x={x(U.start_ns[u])}
              y={lanes[u] * lane + 1}
              width={Math.max(x(U.end_ns[u]) - x(U.start_ns[u]) - 1, 1)}
              height={lane - 2}
              rx={1.5}
              className={"bar" + (on ? "" : " off") + (U.errors[u] ? " error" : "") + (selected?.has(u) ? " sel" : "") + (hovered?.has(u) ? " hov" : "")}
              onClick={() => (onSelect ? onSelect(u) : (location.hash = href.unit(u)))}
              onMouseEnter={() => onHover?.(u)}
              onMouseMove={(e) => {
                const r = box.current!.getBoundingClientRect();
                setHover({ u, x: e.clientX - r.left, y: e.clientY - r.top });
              }}
            />
          );
        })}
      </svg>
      {hover && (
        <div className="tooltip" style={{ left: Math.min(hover.x + 12, width - 300), top: hover.y + 16 }}>
          <div className="mono strong">{m.unitName(hover.u)}</div>
          <div>
            {dur(m.wall(hover.u))} · {dur(U.start_ns[hover.u])} – {dur(U.end_ns[hover.u])}
          </div>
          {highlight?.units.has(hover.u) && (
            <div>
              {highlight.label}: {dur(highlight.units.get(hover.u)!)}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function niceStep(raw: number): number {
  const p = Math.pow(10, Math.floor(Math.log10(raw)));
  for (const k of [1, 2, 5, 10]) if (raw <= k * p) return k * p;
  return 10 * p;
}
