// SPDX-License-Identifier: Apache-2.0
//
// Includes from units' sources on the left, through project headers, to
// headers from outside on the right. Boxes are filled by their time, and the
// more it is the stronger; those of headers are hatched: they overlap, as
// headers include the same files. A file or an include that is selected shows
// the paths through it. Files that do not fit into a column are counted below
// it, and how many of them a selection reaches.

import { useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent } from "react";
import { at, type Model } from "../data/model";
import { highlightEdge, highlightNode, type Highlight, type IncludeMap as Graph, type MapEdge, type MapNode } from "../data/includeMap";
import type { Sid } from "../data/types";
import { dur, pathParts, plural } from "../format";
import { href } from "../route";
import { Tooltip, usePointer, useScheme, useWidth } from "./hooks";
import { Fact, Name, SelectionBar } from "./ui";

const ROW = 22;
const BOX = 17;
const HEAD = 22;
/** The least of its color a fill has, in percent. */
const FAINT = 35;

/** How near to a line the pointer is at it. */
const NEAR = 5;

/** The curve of an edge: its ends and the points between that bend it. */
type Curve = [number, number, number, number, number, number, number, number];

/** How a line looks: its color (a custom property), opacity, also around its middle, and width. */
interface Stroke {
  color: string;
  alpha: number;
  middle?: number;
  width: number;
}

/**
 * Draws lines. They are on canvases below the boxes: there can be many
 * thousands, which are slow as elements.
 */
function drawLines(canvas: HTMLCanvasElement, width: number, height: number, lines: { curve: Curve; dashed: boolean; stroke: Stroke }[]) {
  const scale = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * scale);
  canvas.height = Math.round(height * scale);
  const g = canvas.getContext("2d");
  if (!g) return;
  g.setTransform(scale, 0, 0, scale, 0, HEAD * scale);
  const style = getComputedStyle(canvas);
  const colors = new Map<string, string>();
  const color = (name: string) => colors.get(name) ?? (colors.set(name, style.getPropertyValue(name).trim()), colors.get(name)!);
  for (const { curve, dashed, stroke } of lines) {
    g.globalAlpha = stroke.alpha;
    g.strokeStyle = color(stroke.color);
    if (stroke.middle !== undefined) {
      // As #rrggbbaa, like the colors are: there are many to read.
      const faint = color(stroke.color) + Math.round((255 * stroke.middle) / stroke.alpha).toString(16).padStart(2, "0");
      const along = g.createLinearGradient(curve[0], curve[1], curve[6], curve[7]);
      along.addColorStop(0, color(stroke.color));
      along.addColorStop(0.35, faint);
      along.addColorStop(0.65, faint);
      along.addColorStop(1, color(stroke.color));
      g.strokeStyle = along;
    }
    g.lineWidth = stroke.width;
    g.setLineDash(dashed ? [3, 3] : []);
    g.beginPath();
    g.moveTo(curve[0], curve[1]);
    g.bezierCurveTo(curve[2], curve[3], curve[4], curve[5], curve[6], curve[7]);
    g.stroke();
  }
}

/** The line at a place, of those allowed. */
function lineAt(lines: { edge: MapEdge; curve: Curve }[], x: number, y: number, allowed: (e: MapEdge) => boolean): MapEdge | null {
  let best: MapEdge | null = null;
  let least = NEAR * NEAR;
  for (const { edge, curve: [x0, y0, x1, y1, x2, y2, x3, y3] } of lines) {
    // A curve is inside the box of its points.
    if (x < Math.min(x0, x1, x2, x3) - NEAR || x > Math.max(x0, x1, x2, x3) + NEAR) continue;
    if (y < Math.min(y0, y3) - NEAR || y > Math.max(y0, y3) + NEAR || !allowed(edge)) continue;
    const steps = Math.ceil((Math.abs(x3 - x0) + Math.abs(y3 - y0)) / NEAR) + 8;
    for (let i = 0; i <= steps; i++) {
      const t = i / steps;
      const s = 1 - t;
      const dx = s * s * s * x0 + 3 * s * s * t * x1 + 3 * s * t * t * x2 + t * t * t * x3 - x;
      const dy = s * s * s * y0 + 3 * s * s * t * y1 + 3 * s * t * t * y2 + t * t * t * y3 - y;
      const d = dx * dx + dy * dy;
      if (d <= least) [best, least] = [edge, d];
    }
  }
  return best;
}

type Target = MapNode | MapEdge;
const isEdge = (t: Target): t is MapEdge => "id" in t;

const base = (p: string) => p.slice(p.lastIndexOf("/") + 1);
/** The pages of a file: a header's, or those of a source's units. */
function pagesOf(m: Model, n: MapNode): { label: string; to: string }[] {
  if (n.kind !== "source") return m.headerMap.has(n.file) ? [{ label: "Open page", to: href.header(n.file) }] : [];
  const of = m.unitsOf(n.file);
  return of.map((u) => ({ label: of.length === 1 ? "Open page" : m.str(m.view.units.variant[u]) || base(m.unitName(u)), to: href.unit(u) }));
}

const KINDS = { source: "Units", project: "Project headers", external: "Headers from outside" };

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
  const [box, width] = useWidth(1150);
  const pointer = usePointer<{ title: string; text: string }>(box);
  const hatch = "im" + useId().replace(/\W/g, "");
  const [hovered, setHovered] = useState<Target | null>(null);
  const [selected, setSelected] = useState<Target | null>(null);
  /** The column whose other files are listed. */
  const [listed, setListed] = useState<number | null>(null);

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
    const ofNode = new Map<MapNode, [MapNode, number][]>();
    for (const e of edges) {
      at(ofNode, e.from, () => []).push([e.to, e.units.size]);
      at(ofNode, e.to, () => []).push([e.from, e.units.size]);
    }
    // Project headers move towards what they are connected to.
    for (let round = 0; round < 6; round++) {
      for (const list of columns) {
        if (list[0]?.kind !== "project") continue;
        const middle = (n: MapNode) => {
          let sum = 0;
          let weight = 0;
          for (const [o, units] of ofNode.get(n) ?? []) {
            sum += y.get(o)! * units;
            weight += units;
          }
          return weight ? sum / weight : 0;
        };
        const pos = new Map(list.map((n) => [n, middle(n)]));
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
  const w = Math.min(120, Math.max((width / C) * 0.6, 8));
  const share = (n: MapNode) => n.value / layout.max[n.kind];
  /** Room for words below a column. */
  const roomy = width / C >= 90;
  const x = (c: number) => (c * (width - w)) / Math.max(C - 1, 1);
  const name = (n: MapNode) => m.str(n.file);
  const leave = () => {
    setHovered(null);
    pointer.leave();
  };
  const click = (t: Target) => setSelected(selected === t ? null : t);
  const what = (n: MapNode) =>
    n.kind === "source"
      ? `${dur(n.value)} front end` + (single ? "" : ` in ${plural(n.units.size, "unit")}`)
      : `${dur(n.value)} with includes` + (single ? "" : `, in ${plural(n.units.size, "unit")}`);
  const about = (e: MapEdge) =>
    single ? (e.read.size ? "It read the file" : "The file was already read") : `in ${plural(e.units.size, "unit")}; it read the file in ${e.read.size}, in the others that was already read`;

  const height = layout.height + HEAD + 4;
  const lines = useMemo(() => {
    const curve = (e: MapEdge): Curve => {
      const x0 = x(e.from.column) + w;
      const y0 = layout.y.get(e.from)! + BOX / 2;
      const x1 = x(e.to.column);
      const y1 = layout.y.get(e.to)! + BOX / 2;
      // Back to the left or within a column: a short way around.
      const d = e.to.column > e.from.column ? Math.max((x1 - x0) / 2, 12) : 40;
      return [x0, y0, x0 + d, y0, x1 - d, y1, x1, y1];
    };
    return layout.edges.map((edge) => ({ edge, curve: curve(edge), dashed: edge.read.size === 0 }));
  }, [layout, width]);
  const part = single || focus !== undefined;
  const scheme = useScheme();
  const below = useRef<HTMLCanvasElement>(null);
  const above = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    // What they connect is told at their ends, where there is room for them.
    const stroke = part ? { color: "--muted", alpha: 0.6, middle: 0.15, width: 1.2 } : { color: "--muted", alpha: 0.3, middle: 0.075, width: 1.2 };
    drawLines(below.current!, width, height, lines.map((l) => ({ ...l, stroke })));
  }, [lines, width, height, part, scheme]);
  // What is selected, above all lines.
  useLayoutEffect(() => {
    const on: Stroke = { color: "--accent", alpha: part ? 0.8 : 0.7, width: 1.2 };
    const stroke = (e: MapEdge): Stroke | null => {
      if (!light) return null;
      if (active === e) return { color: "--accent", alpha: 1, width: 2.2 };
      if (light.edges.has(e.id)) return on;
      return light.other?.has(e.id) ? { color: "--ph-opt", alpha: 0.9, width: 1.2 } : null;
    };
    const lit = lines.flatMap((l) => {
      const s = stroke(l.edge);
      return s ? [{ ...l, stroke: s }] : [];
    });
    drawLines(above.current!, width, height, lit);
  }, [lines, width, height, part, scheme, light, active]);
  // Of a selection, only its lines can be pointed at.
  const lineUnder = (ev: MouseEvent) => {
    if ((ev.target as Element).closest(".im-node, .im-more")) return null;
    const r = box.current!.getBoundingClientRect();
    return lineAt(lines, ev.clientX - r.left, ev.clientY - r.top - HEAD, (e) => !fixed || fixed.edges.has(e.id) || !!fixed.other?.has(e.id));
  };
  const point = (ev: MouseEvent) => {
    if ((ev.target as Element).closest(".im-node")) return;
    const e = lineUnder(ev);
    if (e !== hovered) setHovered(e);
    if (e) pointer.point(ev, { title: `${base(name(e.from))} includes ${base(name(e.to))}`, text: about(e) });
    else if (pointer.at) pointer.leave();
  };
  const clickLine = (ev: MouseEvent) => {
    const e = lineUnder(ev);
    if (e) click(e);
  };
  const reached = (list: MapNode[], h: Highlight | null) => (h ? list.filter((n) => h.nodes.has(n.file)) : list);

  const boxes = useMemo(
    () =>
      layout.columns.flat().map((n) => (
        <g
          key={n.file}
          transform={`translate(${x(n.column)} ${layout.y.get(n)})`}
          className={"im-node " + n.kind + (!light || light.nodes.has(n.file) ? "" : " dim") + (active === n ? " sel" : "") + (n.file === focus ? " focus" : "")}
          onMouseEnter={() => setHovered(n)}
          onMouseLeave={leave}
          onMouseMove={(ev) => pointer.point(ev, { title: name(n), text: what(n) })}
          onClick={() => click(n)}
        >
          <rect className="ground" x={-1} y={-1} width={w + 2} height={BOX + 2} rx={4} />
          <rect className="box" width={w} height={BOX} rx={3} />
          <rect className="fill" width={Math.max(w * share(n), 2)} height={BOX} rx={3} style={{ "--strength": `${FAINT + (100 - FAINT) * share(n)}%` } as CSSProperties} />
          {n.kind !== "source" && <rect className="over" width={Math.max(w * share(n), 2)} height={BOX} rx={3} fill={`url(#${hatch})`} />}
        </g>
      )),
    [layout, width, light, active, selected, focus, hatch],
  );
  return (
    <div className={"include-map" + (part ? " part" : "")}>
      {selected && fixed ? (
        <Selected m={m} target={selected} light={fixed} edges={graph.edges} single={single} focus={focus} onClose={() => setSelected(null)} />
      ) : (
        <div className="im-bar">
          <Legend single={single} most={layout.max.project} />
        </div>
      )}
      <div ref={box} className="im-box" onMouseLeave={leave}>
        <canvas ref={below} className={light ? "dim" : undefined} style={{ width, height }} />
        <canvas ref={above} style={{ width, height }} />
        <svg
          width={width}
          height={height}
          role="img"
          aria-label="Includes of the project"
          className={hovered && isEdge(hovered) ? "on-line" : undefined}
          onMouseMove={point}
          onClick={clickLine}
        >
          <defs>
            <pattern id={hatch} className="im-hatch" width="5" height="5" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
              <line x1="0" y1="0" x2="0" y2="5" />
            </pattern>
          </defs>
          {layout.columns.map((list, c) => {
            const kind = list[0]?.kind;
            return kind && layout.columns[c - 1]?.[0]?.kind !== kind ? (
              <text key={c} className="im-head" x={c > 0 && c === C - 1 ? width : x(c)} y={12} textAnchor={c > 0 && c === C - 1 ? "end" : "start"}>
                {KINDS[kind]}
              </text>
            ) : null;
          })}
          <g transform={`translate(0 ${HEAD})`}>
            {boxes}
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
                  {light ? (roomy ? `${n} of ${list.length} more` : `${n}/${list.length}`) : roomy ? `${list.length} more` : `+${list.length}`}
                  {!roomy && <title>{light ? `${n} of ${list.length} more` : `${list.length} more`}</title>}
                </text>
              );
            })}
          </g>
        </svg>
        {pointer.at && (
          <Tooltip at={pointer.at} width={width} title={pointer.at.of.title}>
            <div>{pointer.at.of.text}</div>
          </Tooltip>
        )}
      </div>
      {listed !== null && layout.more.has(listed) && <More m={m} all={layout.more.get(listed)!} list={reached(layout.more.get(listed)!, fixed)} of={fixed !== null} />}
    </div>
  );
}

function FileName({ m, n }: { m: Model; n: MapNode }) {
  const path = m.str(n.file);
  const pages = pagesOf(m, n);
  return pages.length === 1 ? (
    <a className="mono" href={pages[0].to} title={path}>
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

function Legend({ single, most }: { single: boolean; most: number }) {
  return (
    <div className="im-legend">
      <span title="Filled by its front end's time, without garbage collection and gnumonic's own">
        <i className="im-swatch source" /> unit
      </span>
      <span title={"Filled by the front end's time for it and all it includes: reading them, their functions' bodies, what they declare and what their lines request" + (single ? "" : ", in all units") + "; partly estimated from samples"}>
        <i className="im-swatch project" /> project header
      </span>
      <span title={"Filled by the front end's time for it and all it includes" + (single ? "" : ", in all units") + "; partly estimated from samples"}>
        <i className="im-swatch external" /> header from outside
      </span>
      <span title="A full box of a header">full: {dur(most)}</span>
      <span title={single ? "The include read the file" : "The include read the file in some unit"}>
        <i className="im-sample" /> read
      </span>
      <span title={single ? "The file was already read" : "In no unit did the include read the file: it was already read"}>
        <i className="im-sample skipped" /> already read
      </span>
      <span title="With a file or an include selected: the paths through it">
        <i className="im-dot" /> selected path
      </span>
      <span title="With an include selected: the other paths to the file it names, in the units that have it">
        <i className="im-dot other" /> other path
      </span>
    </div>
  );
}

/** What is selected: its name and pages, and what is known of it. */
function Selected({ m, target, light, edges, single, focus, onClose }: { m: Model; target: Target; light: Highlight; edges: MapEdge[]; single: boolean; focus?: Sid; onClose: () => void }) {
  const here = (n: MapNode) => n.file === focus || (single && n.kind === "source");
  // A file with one page leads to it by its name; those of a source's units are listed.
  const named = (n: MapNode, name: string) => {
    const of = here(n) ? [] : pagesOf(m, n);
    const shown = <Name parts={pathParts(name)} />;
    return of.length === 1 ? (
      <a className="name-link" href={of[0].to}>
        {shown}
      </a>
    ) : (
      shown
    );
  };
  const pages = (nodes: MapNode[]) =>
    nodes
      .filter((n) => !here(n))
      .flatMap((n) => {
        const of = pagesOf(m, n);
        return (of.length > 1 ? of : []).map((p) => (
          <a key={p.to} href={p.to} title={`Open the page of ${m.str(n.file)}`}>
            {p.label}
          </a>
        ));
      });
  if (isEdge(target)) {
    const other = light.otherUnits ?? 0;
    const outside = target.to.kind === "external" ? "; headers from outside can lead to it as well, which is not shown" : "";
    const others = "Other includes of the project lead to the file too, in these units" + outside;
    const none = "No other include of the project leads to the file, in these units" + outside;
    const name = (
      <>
        {named(target.from, base(m.str(target.from.file)))} <span className="muted">includes</span> {named(target.to, base(m.str(target.to.file)))}
      </>
    );
    return (
      <SelectionBar kind="include" name={name} mono links={pages([target.from, target.to])} onClose={onClose}>
        {single ? (
          <>
            <Fact value={target.read.size ? "read" : "already read"} label={target.read.size ? "the file" : ""} />
            <Fact value={other ? "other" : "no other"} label="paths to it" title={other ? others : none} kind={other ? "other" : undefined} />
          </>
        ) : (
          <>
            <Fact value={target.units.size} label="units" title="Units with this include" />
            <Fact value={target.read.size} label="reading it" title="Units in which it read the file; in the others that was already read" />
            <Fact value={other} label="other paths" title={others} kind="other" />
            <Fact value={target.units.size - other} label="no other path" title={none} />
          </>
        )}
      </SelectionBar>
    );
  }
  const into = edges.filter((e) => e.to === target).length;
  const kind = { source: "unit", project: "project header", external: "header from outside" }[target.kind];
  return (
    <SelectionBar kind={kind} name={named(target, m.str(target.file))} mono links={pages([target])} onClose={onClose}>
      {target.kind === "source" ? (
        <Fact value={dur(target.value)} label="front end" title="Without garbage collection and gnumonic's own time" />
      ) : (
        <>
          <Fact value={dur(target.own)} label="itself" title={"The front end's time for it, without what it includes: reading it, its functions' bodies, what it declares and what its lines request" + (single ? "" : ", in all units") + "; partly estimated from samples"} />
          <Fact value={dur(target.value)} label="with includes" title={"The same for it and all it includes" + (single ? "" : ", in all units")} />
        </>
      )}
      {!single && <Fact value={target.units.size} label={target.units.size === 1 ? "unit" : "units"} />}
      {target.kind !== "source" && <Fact value={into} label={into === 1 ? "includer" : "includers"} title="Files of the project with an include of it" />}
    </SelectionBar>
  );
}
