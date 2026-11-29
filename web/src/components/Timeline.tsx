// SPDX-License-Identifier: Apache-2.0
//
// Compiler processes over the build's wall time, one bar per process from its
// start to its end. Given a set of units, those are drawn in the accent color
// and the rest faintly. Clicking a bar opens the unit, or, given onSelect,
// selects it: the selected units stand out and the rest fade. Processes that the
// report is not of are drawn the faintest, and cannot be selected.

import { useMemo } from "react";
import type { Model, PerUnit } from "../data/model";
import { href } from "../route";
import { dur } from "../format";
import { Tooltip, usePointer, useWidth } from "./hooks";
import { HScrollbar, useHZoom, ZoomButtons } from "./hzoom";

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
  const [box, width] = useWidth(800);
  const O = m.view.others;
  const pointer = usePointer<number>(box);

  // Units, and after them the other processes.
  const start = (r: number) => (r < m.nUnits ? U.start_ns[r] : O.start_ns[r - m.nUnits]);
  const end = (r: number) => (r < m.nUnits ? U.end_ns[r] : O.end_ns[r - m.nUnits]);

  const { lanes, nLanes, others, last } = useMemo(() => {
    const others = O.start_ns.map((_, i) => m.nUnits + i);
    const order = [...m.units, ...others].sort((x, y) => start(x) - start(y));
    const laneEnd: number[] = [];
    const lanes = new Array<number>(order.length);
    for (const r of order) {
      let l = laneEnd.findIndex((t) => t <= start(r));
      if (l < 0) {
        l = laneEnd.length;
        laneEnd.push(0);
      }
      laneEnd[l] = end(r);
      lanes[r] = l;
    }
    return { lanes, nLanes: laneEnd.length, others, last: laneEnd.reduce((a, b) => Math.max(a, b), 0) };
  }, [m]);

  const span = Math.max(m.view.build.wall_ns, last, 1);
  // Down to a tenth of a second across.
  const z = useHZoom(box, width, Math.max(1, span / 1e8));
  const x = (t: number) => z.x(t / span);
  const H = nLanes * lane + AXIS;
  // Ticks over what is in view.
  const shown = span / z.view.scale;
  const step = niceStep(shown / Math.max(2, Math.floor(width / 120)));
  const ticks: number[] = [];
  for (let t = Math.ceil((z.view.from * span) / step) * step; t <= z.view.from * span + shown; t += step) ticks.push(t);

  // Highlighted, selected and hovered bars on top.
  const rank = (u: number) => (hovered?.has(u) ? 3 : selected?.has(u) ? 2 : highlight?.units.has(u) ? 1 : 0);
  const order = [...m.units].sort((a, b) => rank(a) - rank(b));

  const place = (r: number) => ({
    x: x(start(r)),
    y: lanes[r] * lane + 1,
    width: Math.max(x(end(r)) - x(start(r)) - 1, 1),
    height: lane - 2,
    rx: 1.5,
  });
  const at = pointer.at?.of ?? null;
  const other = at !== null && at >= m.nUnits ? O.source[at - m.nUnits] : null;

  return (
    <div
      className="timeline"
      ref={box}
      onMouseLeave={() => {
        pointer.leave();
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
        {others.map((r) => (
          <rect key={r} {...place(r)} className="bar other" onMouseMove={(e) => pointer.point(e, r)} onMouseLeave={pointer.leave} />
        ))}
        {order.map((u) => {
          const on = selected ? selected.has(u) : !highlight || highlight.units.has(u);
          return (
            <rect
              key={u}
              {...place(u)}
              className={"bar" + (on ? "" : " off") + (U.errors[u] ? " error" : "") + (selected?.has(u) ? " sel" : "") + (hovered?.has(u) ? " hov" : "")}
              onClick={() => (onSelect ? onSelect(u) : (location.hash = href.unit(u)))}
              onMouseEnter={() => onHover?.(u)}
              onMouseMove={(e) => pointer.point(e, u)}
            />
          );
        })}
      </svg>
      <ZoomButtons z={z} />
      <HScrollbar z={z} />
      {pointer.at && at !== null && (
        <Tooltip at={pointer.at} width={width} title={other === null ? m.unitName(at) : other < 0 ? "Another compiler" : m.str(other)}>
          <div>
            {dur(end(at) - start(at))} · {dur(start(at))} – {dur(end(at))}
          </div>
          {other !== null && <div className="muted">Not in this report</div>}
          {highlight?.units.has(at) && (
            <div>
              {highlight.label}: {dur(highlight.units.get(at)!)}
            </div>
          )}
        </Tooltip>
      )}
    </div>
  );
}

function niceStep(raw: number): number {
  const p = Math.pow(10, Math.floor(Math.log10(raw)));
  for (const k of [1, 2, 5, 10]) if (raw <= k * p) return k * p;
  return 10 * p;
}
