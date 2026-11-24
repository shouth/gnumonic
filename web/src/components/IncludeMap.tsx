// SPDX-License-Identifier: Apache-2.0
//
// The project's includes from units' sources on the left, through project
// headers, to headers from outside on the right. Boxes are filled by their
// time; a file or an include that is selected shows the paths through it.

import { useEffect, useMemo, useRef, useState } from "react";
import type { Model } from "../data/model";
import { buildIncludeMap, highlightEdge, highlightNode, type Highlight, type MapEdge, type MapNode } from "../data/includeMap";
import { dur } from "../format";
import { href } from "../route";

const ROW = 22;
const BOX = 17;
const KEEP = 28;
const HEAD = 22;

interface Place {
  n: MapNode;
  x: number;
  y: number;
}

const units = (n: number) => `${n} unit${n === 1 ? "" : "s"}`;
const base = (p: string) => p.slice(p.lastIndexOf("/") + 1);

export function IncludeMap({ m }: { m: Model }) {
  const map = useMemo(() => buildIncludeMap(m), [m]);
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(1150);
  const [hovered, setHovered] = useState<MapNode | MapEdge | null>(null);
  const [selected, setSelected] = useState<MapNode | MapEdge | null>(null);
  const [tip, setTip] = useState<{ title: string; text: string; x: number; y: number } | null>(null);
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const layout = useMemo(() => {
    if (!map) return null;
    const columns: MapNode[][] = Array.from({ length: map.columns }, () => []);
    for (const n of map.nodes.values()) columns[n.column].push(n);
    const hidden: { count: number; column: number }[] = [];
    const shown = new Set<MapNode>();
    columns.forEach((list, c) => {
      list.sort((a, b) => b.value - a.value);
      const cut = list.length > KEEP + 1 ? KEEP : list.length;
      if (cut < list.length) hidden.push({ count: list.length - cut, column: c });
      list.length = cut;
      list.forEach((n) => shown.add(n));
    });
    const rows = Math.max(...columns.map((l) => l.length)) + (hidden.length ? 1 : 0);
    const place = new Map<MapNode, Place>();
    // Files that are included most are in the middle of their column: start by time, then move towards what they are connected to.
    const edges = map.edges.filter((e) => shown.has(e.from) && shown.has(e.to));
    const put = () =>
      columns.forEach((list, c) => {
        const first = c === 0 || c === columns.length - 1 ? 0 : ((rows - list.length) / 2) * ROW;
        list.forEach((n, i) => place.set(n, { n, x: c, y: first + i * ROW }));
      });
    put();
    for (let round = 0; round < 6; round++) {
      for (const list of columns.slice(1, -1)) {
        const at = (n: MapNode) => {
          let sum = 0;
          let weight = 0;
          for (const e of edges) {
            const o = e.from === n ? e.to : e.to === n ? e.from : null;
            if (!o) continue;
            sum += place.get(o)!.y * e.units.size;
            weight += e.units.size;
          }
          return weight ? sum / weight : 0;
        };
        const pos = new Map(list.map((n) => [n, at(n)]));
        list.sort((a, b) => pos.get(a)! - pos.get(b)!);
      }
      put();
    }
    const most = (kind: MapNode["kind"]) => Math.max(1, ...[...map.nodes.values()].filter((n) => n.kind === kind).map((n) => n.value));
    return { columns, place, edges, hidden, height: rows * ROW, max: { source: most("source"), project: Math.max(most("project"), most("external")), external: Math.max(most("project"), most("external")) } };
  }, [map]);

  const active = hovered ?? selected;
  const light: Highlight | null = useMemo(() => (map && active ? ("id" in active ? highlightEdge(map, active) : highlightNode(map, active)) : null), [map, active]);
  if (!map || !layout) return null;

  const C = map.columns;
  const w = Math.min(150, (width / C) * 0.74);
  const x = (c: number) => (c * (width - w)) / Math.max(C - 1, 1);
  const name = (n: MapNode) => m.str(n.file);
  const chars = Math.floor((w - 8) / 6.3);
  const short = (s: string) => (s.length > chars ? s.slice(0, chars - 1) + "…" : s);
  const point = (e: React.MouseEvent, title: string, text: string) => {
    const r = box.current!.getBoundingClientRect();
    setTip({ title, text, x: e.clientX - r.left, y: e.clientY - r.top });
  };
  const click = (t: MapNode | MapEdge) => setSelected(selected === t ? null : t);
  const what = (n: MapNode) =>
    n.kind === "source"
      ? `${dur(n.value)} preprocessing in ${units(n.units.size)}`
      : `${dur(n.value)} below it (reading it and all it includes), in ${units(n.units.size)}`;
  const about = (e: MapEdge) => `in ${units(e.units.size)}; it read the file in ${e.read.size}, in the others that was already read`;

  const edgePath = (e: MapEdge) => {
    const a = layout.place.get(e.from)!;
    const b = layout.place.get(e.to)!;
    const x0 = x(a.x) + w;
    const y0 = a.y + BOX / 2;
    const x1 = x(b.x);
    const y1 = b.y + BOX / 2;
    if (b.x > a.x) {
      const d = Math.max((x1 - x0) / 2, 12);
      return `M ${x0} ${y0} C ${x0 + d} ${y0}, ${x1 - d} ${y1}, ${x1} ${y1}`;
    }
    // Back to the left or within a column.
    return `M ${x0} ${y0} C ${x0 + 40} ${y0}, ${x1 - 40} ${y1}, ${x1} ${y1}`;
  };
  const edgeClass = (e: MapEdge) => {
    if (!light) return "im-edge";
    if (active === e) return "im-edge on sel";
    if (light.edges.has(e.id)) return "im-edge on";
    if (light.other?.has(e.id)) return "im-edge other";
    return "im-edge dim";
  };
  const edgeWidth = (e: MapEdge) => {
    const n = light ? (light.edges.get(e.id) ?? light.other?.get(e.id))?.size ?? 0 : e.units.size;
    return 0.8 + (3.2 * n) / m.nUnits;
  };
  const drawn = light ? [...layout.edges].sort((a, b) => Number(light.edges.has(a.id)) - Number(light.edges.has(b.id))) : layout.edges;

  return (
    <div className="include-map">
      <div
        ref={box}
        className="im-box"
        onMouseLeave={() => {
          setHovered(null);
          setTip(null);
        }}
      >
        <svg width={width} height={layout.height + HEAD + 4} role="img" aria-label="The project's includes">
          <text className="im-head" x={0} y={12}>units</text>
          {C > 2 && <text className="im-head" x={x(1)} y={12}>project headers</text>}
          <text className="im-head" x={x(C - 1)} y={12}>headers from outside</text>
          <g transform={`translate(0 ${HEAD})`} onClick={(e) => e.target === e.currentTarget && setSelected(null)}>
            {drawn.map((e) => (
              <path key={e.id} className={edgeClass(e) + (e.read.size === 0 ? " skipped" : "")} d={edgePath(e)} strokeWidth={edgeWidth(e)} />
            ))}
            {/* Wider, invisible lines to point at. */}
            {drawn
              .filter((e) => !light || light.edges.has(e.id) || light.other?.has(e.id) || active === e)
              .map((e) => (
                <path
                  key={"p" + e.id}
                  className="im-pick"
                  d={edgePath(e)}
                  onMouseEnter={() => setHovered(e)}
                  onMouseLeave={() => setHovered(null)}
                  onMouseMove={(ev) => point(ev, `${base(name(e.from))} → ${base(name(e.to))}`, about(e))}
                  onClick={() => click(e)}
                />
              ))}
            {[...layout.place.values()].map(({ n, x: c, y }) => {
              const on = !light || light.nodes.has(n.file);
              const fill = n.value / layout.max[n.kind];
              return (
                <g
                  key={n.file}
                  transform={`translate(${x(c)} ${y})`}
                  className={"im-node " + n.kind + (on ? "" : " dim") + (active === n ? " sel" : "")}
                  onMouseEnter={() => setHovered(n)}
                  onMouseLeave={() => {
                    setHovered(null);
                    setTip(null);
                  }}
                  onMouseMove={(ev) => point(ev, name(n), what(n))}
                  onClick={() => click(n)}
                >
                  <rect className="bg" width={w} height={BOX} rx={2} />
                  <rect className="fill" width={Math.max(w * fill, 1)} height={BOX} rx={2} />
                  <text x={4} y={12.5}>{short(base(name(n)))}</text>
                </g>
              );
            })}
            {layout.hidden.map((h) => (
              <text key={h.column} className="im-head" x={x(h.column)} y={KEEP * ROW + 12}>
                {h.count} more
              </text>
            ))}
          </g>
        </svg>
        {tip && (
          <div className="tooltip" style={{ left: Math.min(tip.x + 14, width - 320), top: tip.y + 16 }}>
            <div className="mono strong">{tip.title}</div>
            <div>{tip.text}</div>
          </div>
        )}
      </div>
      <Detail m={m} target={selected ?? hovered} light={selected ? (("id" in selected ? highlightEdge(map, selected) : highlightNode(map, selected))) : light} edges={map.edges} />
    </div>
  );
}

/** What is selected, in words and numbers. */
function Detail({ m, target, light, edges }: { m: Model; target: MapNode | MapEdge | null; light: Highlight | null; edges: MapEdge[] }) {
  if (!target || !light) {
    return <p className="im-detail muted">Boxes are filled by time: of a unit, its preprocessing; of a header, that of it and all it includes, in all units. Lines are includes. Select a file or a line to see the paths through it.</p>;
  }
  const str = (n: MapNode) => <span className="mono">{base(m.str(n.file))}</span>;
  if ("id" in target) {
    const other = light.otherUnits?.size ?? 0;
    return (
      <p className="im-detail">
        {str(target.from)} includes {str(target.to)} in <b>{units(target.units.size)}</b>; it read the file in {target.read.size}. Other includes of the project lead to {str(target.to)} too in <b>{other}</b>{" "}
        of these units (dashed), and none does in <b>{target.units.size - other}</b>
        {target.to.kind === "external" && "; headers from outside can lead to it as well, which is not shown"}.
      </p>
    );
  }
  const into = edges.filter((e) => e.to === target);
  const link = m.headerMap.has(target.file) ? href.header(target.file) : undefined;
  return (
    <p className="im-detail">
      <span className="mono">{m.str(target.file)}</span>
      {link && (
        <a className="bt-link" href={link} title="Open its page">
          →
        </a>
      )}
      {target.kind === "source" ? (
        <>
          : compiled in <b>{units(target.units.size)}</b>, {dur(target.value)} preprocessing.
        </>
      ) : (
        <>
          : in <b>{units(target.units.size)}</b>, <b>{dur(target.value)}</b> reading it and all it includes. {into.length} file{into.length === 1 ? "" : "s"} of the project include it directly.
        </>
      )}
    </p>
  );
}
