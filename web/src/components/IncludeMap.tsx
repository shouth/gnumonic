// SPDX-License-Identifier: Apache-2.0
//
// Includes from units' sources on the left, through project headers, to
// headers from outside on the right. Boxes are filled by their time; a file or
// an include that is selected shows the paths through it. Files that do not
// fit into a column are counted below it, and how many of them a selection
// reaches.

import { useEffect, useMemo, useRef, useState } from "react";
import type { Model } from "../data/model";
import { highlightEdge, highlightNode, type Highlight, type IncludeMap as Graph, type MapEdge, type MapNode } from "../data/includeMap";
import type { Sid } from "../data/types";
import { dur } from "../format";
import { href } from "../route";

const ROW = 22;
const BOX = 17;
const HEAD = 22;

type Target = MapNode | MapEdge;
const isEdge = (t: Target): t is MapEdge => "id" in t;

const units = (n: number) => `${n} unit${n === 1 ? "" : "s"}`;
const base = (p: string) => p.slice(p.lastIndexOf("/") + 1);
const KINDS = { source: "units", project: "project headers", external: "headers from outside" };

interface Props {
  m: Model;
  graph: Graph;
  /** The files a column shows. */
  keep?: number;
  /** The file the graph is about. */
  focus?: Sid;
  /** It is of one unit. */
  single?: boolean;
}

export function IncludeMap({ m, graph, keep = 28, focus, single = false }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(1150);
  const [hovered, setHovered] = useState<Target | null>(null);
  const [selected, setSelected] = useState<Target | null>(null);
  /** The column whose other files are listed. */
  const [listed, setListed] = useState<number | null>(null);
  const [tip, setTip] = useState<{ title: string; text: string; x: number; y: number } | null>(null);
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const layout = useMemo(() => {
    const columns: MapNode[][] = Array.from({ length: graph.columns }, () => []);
    for (const n of graph.nodes.values()) columns[n.column].push(n);
    const more = new Map<number, MapNode[]>();
    columns.forEach((list, c) => {
      list.sort((a, b) => b.value - a.value);
      if (list.length > keep + 1) more.set(c, list.splice(keep));
    });
    const shown = new Set(columns.flat());
    const edges = graph.edges.filter((e) => shown.has(e.from) && shown.has(e.to));
    const rows = Math.max(...columns.map((l, c) => l.length + (more.has(c) ? 1 : 0)));
    const y = new Map<MapNode, number>();
    const put = () =>
      columns.forEach((list, c) => {
        const first = more.has(c) ? 0 : ((rows - list.length) / 2) * ROW;
        list.forEach((n, i) => y.set(n, first + i * ROW));
      });
    put();
    // Project headers move towards what they are connected to.
    for (let round = 0; round < 6; round++) {
      for (const list of columns) {
        if (list[0]?.kind !== "project") continue;
        const at = (n: MapNode) => {
          let sum = 0;
          let weight = 0;
          for (const e of edges) {
            const o = e.from === n ? e.to : e.to === n ? e.from : null;
            if (!o) continue;
            sum += y.get(o)! * e.units.size;
            weight += e.units.size;
          }
          return weight ? sum / weight : 0;
        };
        const pos = new Map(list.map((n) => [n, at(n)]));
        list.sort((a, b) => pos.get(a)! - pos.get(b)!);
      }
      put();
    }
    const most = (of: (n: MapNode) => boolean) => Math.max(1, ...[...graph.nodes.values()].filter(of).map((n) => n.value));
    const headers = most((n) => n.kind !== "source");
    return { columns, more, edges, y, height: rows * ROW, max: { source: most((n) => n.kind === "source"), project: headers, external: headers } };
  }, [graph, keep]);

  const show = (t: Target | null) => (t ? (isEdge(t) ? highlightEdge(graph, t) : highlightNode(graph, t)) : null);
  const active = hovered ?? selected;
  const light = useMemo(() => show(active), [graph, active]);
  const fixed = useMemo(() => show(selected), [graph, selected]);

  const C = graph.columns;
  const w = Math.min(150, (width / C) * 0.74);
  const x = (c: number) => (c * (width - w)) / Math.max(C - 1, 1);
  const name = (n: MapNode) => m.str(n.file);
  const chars = Math.floor((w - 8) / 6.3);
  const short = (s: string) => (s.length > chars ? s.slice(0, chars - 1) + "…" : s);
  const point = (e: React.MouseEvent, title: string, text: string) => {
    const r = box.current!.getBoundingClientRect();
    setTip({ title, text, x: e.clientX - r.left, y: e.clientY - r.top });
  };
  const leave = () => {
    setHovered(null);
    setTip(null);
  };
  const click = (t: Target) => setSelected(selected === t ? null : t);
  const what = (n: MapNode) =>
    n.kind === "source"
      ? `${dur(n.value)} preprocessing` + (single ? "" : ` in ${units(n.units.size)}`)
      : `${dur(n.value)} below it (reading it and all it includes)` + (single ? "" : `, in ${units(n.units.size)}`);
  const about = (e: MapEdge) =>
    single ? (e.read.size ? "It read the file" : "The file was already read") : `in ${units(e.units.size)}; it read the file in ${e.read.size}, in the others that was already read`;

  const path = (e: MapEdge) => {
    const x0 = x(e.from.column) + w;
    const y0 = layout.y.get(e.from)! + BOX / 2;
    const x1 = x(e.to.column);
    const y1 = layout.y.get(e.to)! + BOX / 2;
    // Back to the left or within a column: a short way around.
    const d = e.to.column > e.from.column ? Math.max((x1 - x0) / 2, 12) : 40;
    return `M ${x0} ${y0} C ${x0 + d} ${y0}, ${x1 - d} ${y1}, ${x1} ${y1}`;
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
    return single ? 1.4 : 0.8 + (3.2 * n) / m.nUnits;
  };
  const drawn = light ? [...layout.edges].sort((a, b) => Number(light.edges.has(a.id)) - Number(light.edges.has(b.id))) : layout.edges;
  const reached = (list: MapNode[], h: Highlight | null) => (h ? list.filter((n) => h.nodes.has(n.file)) : list);

  return (
    <div className={"include-map" + (single || focus !== undefined ? " part" : "")}>
      <div ref={box} className="im-box" onMouseLeave={leave}>
        <svg width={width} height={layout.height + HEAD + 4} role="img" aria-label="Includes of the project">
          {layout.columns.map((list, c) => {
            const kind = list[0]?.kind;
            return kind && layout.columns[c - 1]?.[0]?.kind !== kind ? (
              <text key={c} className="im-head" x={x(c)} y={12}>
                {KINDS[kind]}
              </text>
            ) : null;
          })}
          <g transform={`translate(0 ${HEAD})`}>
            {drawn.map((e) => (
              <path key={e.id} className={edgeClass(e) + (e.read.size === 0 ? " skipped" : "")} d={path(e)} strokeWidth={edgeWidth(e)} />
            ))}
            {/* Wider, invisible lines to point at. */}
            {drawn
              .filter((e) => !light || light.edges.has(e.id) || light.other?.has(e.id) || active === e)
              .map((e) => (
                <path
                  key={"p" + e.id}
                  className="im-pick"
                  d={path(e)}
                  onMouseEnter={() => setHovered(e)}
                  onMouseLeave={leave}
                  onMouseMove={(ev) => point(ev, `${base(name(e.from))} → ${base(name(e.to))}`, about(e))}
                  onClick={() => click(e)}
                />
              ))}
            {layout.columns.flat().map((n) => (
              <g
                key={n.file}
                transform={`translate(${x(n.column)} ${layout.y.get(n)})`}
                className={"im-node " + n.kind + (!light || light.nodes.has(n.file) ? "" : " dim") + (active === n ? " sel" : "") + (n.file === focus ? " focus" : "")}
                onMouseEnter={() => setHovered(n)}
                onMouseLeave={leave}
                onMouseMove={(ev) => point(ev, name(n), what(n))}
                onClick={() => click(n)}
              >
                <rect className="bg" width={w} height={BOX} rx={2} />
                <rect className="fill" width={Math.max((w * n.value) / layout.max[n.kind], 1)} height={BOX} rx={2} />
                <text x={4} y={12.5}>{short(base(name(n)))}</text>
              </g>
            ))}
            {[...layout.more].map(([c, list]) => {
              const n = reached(list, light).length;
              return (
                <text
                  key={c}
                  className={"im-more" + (light && n === 0 ? " dim" : "") + (listed === c ? " open" : "")}
                  x={x(c) + 4}
                  y={keep * ROW + 12.5}
                  onClick={() => setListed(listed === c ? null : c)}
                >
                  {light ? `${n} of ${list.length} more` : `${list.length} more`}
                </text>
              );
            })}
          </g>
        </svg>
        {tip && (
          <div className="tooltip" style={{ left: Math.min(tip.x + 14, width - 320), top: tip.y + 16 }}>
            <div className="mono strong">{tip.title}</div>
            <div>{tip.text}</div>
          </div>
        )}
      </div>
      <Detail m={m} target={selected ?? hovered} light={fixed ?? light} edges={graph.edges} single={single} />
      {listed !== null && layout.more.has(listed) && <More m={m} all={layout.more.get(listed)!} list={reached(layout.more.get(listed)!, fixed)} of={fixed !== null} />}
    </div>
  );
}

function FileName({ m, n }: { m: Model; n: MapNode }) {
  const path = m.str(n.file);
  return m.headerMap.has(n.file) ? (
    <a className="mono" href={href.header(n.file)} title={path}>
      {base(path)}
    </a>
  ) : (
    <span className="mono" title={path}>
      {base(path)}
    </span>
  );
}

/** The files of a column that are not shown as boxes: all, or those a selection reaches. */
function More({ m, all, list, of }: { m: Model; all: MapNode[]; list: MapNode[]; of: boolean }) {
  const what = all[0].kind === "source" ? "preprocessing" : "below each";
  return (
    <p className="im-detail">
      {of ? `${list.length} of the ${all.length} more` : `${all.length} more`}, at most {dur((list[0] ?? all[0]).value)} {what}
      {list.length > 0 && ": "}
      {list.map((n, i) => (
        <span key={n.file}>
          {i > 0 && ", "}
          <FileName m={m} n={n} />
        </span>
      ))}
      .
    </p>
  );
}

/** What is selected, in words and numbers. */
function Detail({ m, target, light, edges, single }: { m: Model; target: Target | null; light: Highlight | null; edges: MapEdge[]; single: boolean }) {
  if (!target || !light) {
    return (
      <p className="im-detail muted">
        Boxes are filled by time: of a unit, its preprocessing; of a header, that of it and all it includes{single ? "" : ", in all units"}. Lines are includes
        {single && ", dashed where the file was already read"}. Select a file or a line to see the paths through it.
      </p>
    );
  }
  const str = (n: MapNode) => <span className="mono">{base(m.str(n.file))}</span>;
  if (isEdge(target)) {
    const other = light.otherUnits?.size ?? 0;
    const outside = target.to.kind === "external" && "; headers from outside can lead to it as well, which is not shown";
    if (single) {
      return (
        <p className="im-detail">
          {str(target.from)} includes {str(target.to)}, {target.read.size ? "which read it" : "which was already read"}.{" "}
          {other ? "Other includes of the project lead to it too (dashed)" : "No other include of the project leads to it"}
          {outside}.
        </p>
      );
    }
    return (
      <p className="im-detail">
        {str(target.from)} includes {str(target.to)} in <b>{units(target.units.size)}</b>; it read the file in {target.read.size}. Other includes of the project
        lead to {str(target.to)} too in <b>{other}</b> of these units (dashed), and none does in <b>{target.units.size - other}</b>
        {outside}.
      </p>
    );
  }
  const into = edges.filter((e) => e.to === target).length;
  return (
    <p className="im-detail">
      <span className="mono">{m.str(target.file)}</span>
      {m.headerMap.has(target.file) && (
        <a className="bt-link" href={href.header(target.file)} title="Open its page">
          →
        </a>
      )}
      {target.kind === "source" ? (
        <>
          : {!single && <>compiled in <b>{units(target.units.size)}</b>, </>}
          {dur(target.value)} preprocessing.
        </>
      ) : (
        <>
          : {!single && <>in <b>{units(target.units.size)}</b>, </>}
          <b>{dur(target.value)}</b> reading it and all it includes. {into} file{into === 1 ? "" : "s"} of the project
          include{into === 1 ? "s" : ""} it directly.
        </>
      )}
    </p>
  );
}
