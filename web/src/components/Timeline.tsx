// SPDX-License-Identifier: Apache-2.0
//
// Compiler processes over the build's wall time, one bar per process from its
// start to its end. Given a set of units, those are drawn in the accent color
// and the rest faintly. Clicking a bar opens the unit, or, given onSelect,
// selects it: the selected units stand out and the rest fade. Processes that the
// report is not of are drawn the faintest, and cannot be selected.

import { useMemo } from "react";
import type { Model, PerUnit } from "../data/model";

/** A compiler run on the timeline. Runs the report is of are numbered first, from 0: their numbers select them. */
export interface TimelineRun {
  name: string;
  start: number;
  end: number;
  /** Whether the report is of it; the others are drawn faintly and cannot be selected. */
  inReport: boolean;
  errors: boolean;
  /** Where clicking it leads, when nothing selects. */
  link?: string;
}

/** The runs of a report of the HTML report's data. */
export function modelRuns(m: Model): TimelineRun[] {
  const U = m.view.units;
  const O = m.view.others;
  return [
    ...m.units.map((u) => ({ name: m.unitName(u), start: U.start_ns[u], end: U.end_ns[u], inReport: true, errors: U.errors[u], link: href.unit(u) })),
    ...O.start_ns.map((s, i) => ({ name: O.source[i] < 0 ? "Another compiler" : m.str(O.source[i]), start: s, end: O.end_ns[i], inReport: false, errors: false })),
  ];
}
import { href } from "../route";
import { dur } from "../format";
import { Tooltip, usePointer, useWidth } from "./hooks";
import { HScrollbar, useHZoom, ZoomButtons } from "./hzoom";

interface Props {
  runs: TimelineRun[];
  /** The build's wall time. */
  wall: number;
  /** Units to draw in the accent color, with a value shown on hover. */
  highlight?: { units: PerUnit; label: string };
  lane?: number;
  selected?: ReadonlySet<number> | null;
  onSelect?: (u: number) => void;
  hovered?: ReadonlySet<number> | null;
  onHover?: (u: number | null) => void;
}

const AXIS = 18;

export function Timeline({ runs, wall, highlight, lane = 12, selected = null, onSelect, hovered = null, onHover }: Props) {
  const [box, width] = useWidth(800);
  const pointer = usePointer<number>(box);
  const start = (r: number) => runs[r].start;
  const end = (r: number) => runs[r].end;

  const { lanes, nLanes, units, others, last } = useMemo(() => {
    const all = runs.map((_, i) => i);
    const units = all.filter((r) => runs[r].inReport);
    const others = all.filter((r) => !runs[r].inReport);
    const order = [...all].sort((x, y) => start(x) - start(y));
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
    return { lanes, nLanes: laneEnd.length, units, others, last: laneEnd.reduce((a, b) => Math.max(a, b), 0) };
  }, [runs]);

  const span = Math.max(wall, last, 1);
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
  const order = [...units].sort((a, b) => rank(a) - rank(b));

  const place = (r: number) => ({
    x: x(start(r)),
    y: lanes[r] * lane + 1,
    width: Math.max(x(end(r)) - x(start(r)) - 1, 1),
    height: lane - 2,
    rx: 1.5,
  });
  const at = pointer.at?.of ?? null;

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
              className={"bar" + (on ? "" : " off") + (runs[u].errors ? " error" : "") + (selected?.has(u) ? " sel" : "") + (hovered?.has(u) ? " hov" : "")}
              onClick={() => (onSelect ? onSelect(u) : runs[u].link && (location.hash = runs[u].link))}
              onMouseEnter={() => onHover?.(u)}
              onMouseMove={(e) => pointer.point(e, u)}
            />
          );
        })}
      </svg>
      <ZoomButtons z={z} />
      <HScrollbar z={z} />
      {pointer.at && at !== null && (
        <Tooltip at={pointer.at} width={width} title={runs[at].name}>
          <div>
            {dur(end(at) - start(at))} · {dur(start(at))} – {dur(end(at))}
          </div>
          {!runs[at].inReport && <div className="muted">Not in this report</div>}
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
