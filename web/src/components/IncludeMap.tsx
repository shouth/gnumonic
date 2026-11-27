// SPDX-License-Identifier: Apache-2.0
//
// Includes from units' sources on the left, through project headers, to
// headers from outside on the right, laid out once, in columns by the longest
// way from a source, so that every include goes to the right. It is a map: a
// view moves over it as it is dragged, and zooms with the wheel at the
// pointer; boxes have the files' names when they are large enough. It is
// drawn once at a size, lines and all: moving it moves what is drawn.
// Boxes are filled by their time, the more the stronger; those of headers are
// hatched: they overlap, as headers include the same files. A file or an
// include that is selected shows the paths through it.

import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type PointerEvent } from "react";
import { at, type Model } from "../data/model";
import { highlightEdge, highlightNode, type Highlight, type IncludeMap as Graph, type MapEdge, type MapNode } from "../data/includeMap";
import type { Sid } from "../data/types";
import { dur, pathParts, plural } from "../format";
import { href } from "../route";
import { Tooltip, usePointer, useWidth } from "./hooks";
import { Fact, Name, SelectionBar } from "./ui";

const ROW = 22;
const BOX = 17;
/** A box's width, and the room from a column to the next. */
const WIDE = 170;
const STEP = 220;
/** About how wide a letter of a name is. */
const LETTER = 6.2;
/** The height of the view, at most. */
const VIEW = 600;
const HEAD = 22;
/** The least of its color a fill has, in percent. */
const FAINT = 35;
/** How far it zooms, and from how near names are shown. */
const ZOOM = [0.04, 2] as const;
const NAMED = 0.7;

/** How near to a line the pointer is at it, on the screen. */
const NEAR = 5;

/** The curve of an edge: its ends and the points between that bend it. */
type Curve = [number, number, number, number, number, number, number, number];

/** Where the view is: a point of the map at (x, y) on the screen is at (x, y) * k + (dx, dy). */
interface View {
  dx: number;
  dy: number;
  k: number;
}

const pathOf = ([x0, y0, x1, y1, x2, y2, x3, y3]: Curve) => `M${x0} ${y0}C${x1} ${y1} ${x2} ${y2} ${x3} ${y3}`;


/** The line at a place of the map, within a distance, of those allowed. */
function lineAt(lines: { edge: MapEdge; curve: Curve }[], x: number, y: number, near: number, allowed: (e: MapEdge) => boolean): MapEdge | null {
  let best: MapEdge | null = null;
  let least = near * near;
  for (const { edge, curve: [x0, y0, x1, y1, x2, y2, x3, y3] } of lines) {
    // A curve is inside the box of its points.
    if (x < Math.min(x0, x1, x2, x3) - near || x > Math.max(x0, x1, x2, x3) + near) continue;
    if (y < Math.min(y0, y3) - near || y > Math.max(y0, y3) + near || !allowed(edge)) continue;
    const steps = Math.ceil((Math.abs(x3 - x0) + Math.abs(y3 - y0)) / near) + 8;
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
/** A name cut to so many letters. */
const cut = (name: string, letters: number) => {
  if (name.length <= letters) return name;
  // Of directories and a name, the name is kept.
  const slash = name.lastIndexOf("/");
  if (slash > 0 && name.length - slash <= letters) return "…" + name.slice(name.length - letters + 1);
  return name.slice(0, Math.max(letters - 1, 1)) + "…";
};

/** Names of files: the last part of their paths, with as many directories before as tell them apart. */
const shortNames = new WeakMap<Model, Map<Sid, string>>();
function short(m: Model, file: Sid): string {
  let names = shortNames.get(m);
  if (!names) {
    names = new Map();
    shortNames.set(m, names);
    const files = [...new Set([...m.view.project_graph.from, ...m.view.project_graph.to])];
    const parts = new Map(files.map((f) => [f, m.str(f).split("/")]));
    let left = files;
    for (let k = 1; left.length; k++) {
      const of = (f: Sid) => parts.get(f)!.slice(-k).join("/");
      const count = new Map<string, number>();
      for (const f of left) count.set(of(f), (count.get(of(f)) ?? 0) + 1);
      const next: Sid[] = [];
      for (const f of left) {
        if (count.get(of(f)) === 1 || k >= parts.get(f)!.length) names.set(f, of(f));
        else next.push(f);
      }
      left = next;
    }
  }
  return names.get(file) ?? base(m.str(file));
}

/** The pages of a file: a header's, or those of a source's units. */
function pagesOf(m: Model, n: MapNode): { label: string; to: string }[] {
  if (n.kind !== "source") return m.headerMap.has(n.file) ? [{ label: "Open page", to: href.header(n.file) }] : [];
  const of = m.unitsOf(n.file);
  return of.map((u) => ({ label: of.length === 1 ? "Open page" : m.str(m.view.units.variant[u]) || base(m.unitName(u)), to: href.unit(u) }));
}

const KINDS = { source: "Units", project: "Project headers", external: "Headers from outside" };

const same = (a: Target | null, b: Target) => !!a && isEdge(a) === isEdge(b) && (isEdge(a) ? a.id === (b as MapEdge).id : a.file === (b as MapNode).file);
const clamp = (k: number) => Math.min(ZOOM[1], Math.max(ZOOM[0], k));

interface Props {
  m: Model;
  graph: Graph;
  /** The file the graph is about. */
  focus?: Sid;
  /** It is of one unit. */
  single?: boolean;
}

export function IncludeMap({ m, graph, focus, single = false }: Props) {
  const [outer, room] = useWidth(1150);
  const pointer = usePointer<{ title: string; text: string }>(outer);
  const hatch = "im" + useId().replace(/\W/g, "");
  const [hovered, setHovered] = useState<Target | null>(null);
  const [selected, setSelected] = useState<Target | null>(null);

  const layout = useMemo(() => {
    const columns: MapNode[][] = Array.from({ length: graph.columns }, () => []);
    for (const n of graph.nodes.values()) columns[n.column].push(n);
    for (const list of columns) list.sort((a, b) => b.value - a.value);
    const rows = Math.max(...columns.map((l) => l.length));
    const y = new Map<MapNode, number>();
    const put = () =>
      columns.forEach((list) => {
        const top = HEAD + ((rows - list.length) / 2) * ROW;
        list.forEach((n, i) => y.set(n, top + i * ROW));
      });
    put();
    const ofNode = new Map<MapNode, [MapNode, number][]>();
    for (const e of graph.edges) {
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
    const width = (graph.columns - 1) * STEP + WIDE;
    return { columns, y, width, height: HEAD + rows * ROW + 4, max: { source: most((n) => n.kind === "source"), project: headers, external: headers } };
  }, [graph]);
  const x = (c: number) => c * STEP;
  const share = (n: MapNode) => n.value / layout.max[n.kind];

  // The view: as tall as the map at its size, up to VIEW.
  const height = Math.min(VIEW, layout.height);
  /** All of the map in the view; or a file in the middle of it, at its size. */
  const fit = (): View => {
    const k = clamp(Math.min(room / layout.width, height / layout.height, 1));
    return { k, dx: (room - layout.width * k) / 2, dy: (height - layout.height * k) / 2 };
  };
  const at1 = (n: MapNode): View => ({ k: 1, dx: room / 2 - x(n.column) - WIDE / 2, dy: height / 2 - layout.y.get(n)! - BOX / 2 });
  const [view, setView] = useState<View | null>(null);
  // At first, when the width of the view is known.
  useLayoutEffect(() => {
    if (view) return;
    const n = focus !== undefined ? graph.nodes.get(focus) : undefined;
    setView(n && (layout.width > room || layout.height > height) ? at1(n) : fit());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [room]);
  const v = view ?? fit();
  // The map is drawn once at a size, on a layer that moves under the view:
  // dragging only moves it, and zooming scales it, until it stops and is
  // drawn at the new size.
  const drawn = useRef(v);
  drawn.current = v;
  const live = useRef<View | null>(null);
  const pane = useRef<HTMLDivElement>(null);
  const current = () => live.current ?? drawn.current;
  const place = (n: View) => {
    const s = n.k / drawn.current.k;
    if (pane.current) pane.current.style.transform = `translate(${n.dx}px, ${n.dy}px)` + (s === 1 ? "" : ` scale(${s})`);
  };
  const move = (n: View) => {
    live.current = n;
    place(n);
  };
  useLayoutEffect(() => {
    live.current = null;
    place(v);
  }, [v.dx, v.dy, v.k]);
  const settle = useRef<number | undefined>(undefined);
  const stop = () => {
    clearTimeout(settle.current);
    if (live.current) setView(live.current);
  };
  /** Zooms by a factor, keeping a point of the view (its middle, if not told) where it is; drawn at once, or when it stops. */
  const zoom = (by: number, px = room / 2, py = height / 2, now = true) => {
    const w = current();
    const k = clamp(w.k * by);
    move({ k, dx: px - ((px - w.dx) * k) / w.k, dy: py - ((py - w.dy) * k) / w.k });
    clearTimeout(settle.current);
    if (now) stop();
    else settle.current = window.setTimeout(stop, 150);
  };

  const show = (t: Target | null) => (t ? (isEdge(t) ? highlightEdge(graph, t) : highlightNode(graph, t)) : null);
  const active = hovered ?? selected;
  const light = useMemo(() => show(active), [graph, active]);
  const fixed = useMemo(() => show(selected), [graph, selected]);

  const name = (n: MapNode) => m.str(n.file);
  const leave = () => {
    setHovered(null);
    pointer.leave();
  };
  const click = (t: Target) => setSelected(same(selected, t) ? null : t);
  const what = (n: MapNode) =>
    n.kind === "source"
      ? `${dur(n.value)} front end` + (single ? "" : ` in ${plural(n.units.size, "unit")}`)
      : `${dur(n.value)} with includes` + (single ? "" : `, in ${plural(n.units.size, "unit")}`);
  const about = (e: MapEdge) =>
    single ? (e.read.size ? "It read the file" : "The file was already read") : `in ${plural(e.units.size, "unit")}; it read the file in ${e.read.size}, in the others that was already read`;

  const lines = useMemo(() => {
    const curve = (e: MapEdge): Curve => {
      const x0 = x(e.from.column) + WIDE;
      const y0 = layout.y.get(e.from)! + BOX / 2;
      const x1 = x(e.to.column);
      const y1 = layout.y.get(e.to)! + BOX / 2;
      // Back to the left or within a column: a short way around.
      const d = e.to.column > e.from.column ? Math.max((x1 - x0) / 2, 12) : 40;
      return [x0, y0, x0 + d, y0, x1 - d, y1, x1, y1];
    };
    return graph.edges.map((edge) => ({ edge, curve: curve(edge), dash: edge.read.size === 0 ? [3, 3] : [] }));
  }, [graph, layout]);
  const part = single || focus !== undefined;
  // All lines, once: faint, the more in the middle, so that what they connect
  // is told at their ends. Lines go from left to right, about level: the
  // fading is along x only, the same for all between the same two columns.
  const [strong, middle] = part ? [0.6, 0.15] : [0.3, 0.075];
  const allLines = useMemo(() => {
    const spans = new Map<string, [number, number]>();
    const spanOf = (c: Curve) => {
      const key = `${c[0]}:${c[6]}`;
      if (!spans.has(key)) spans.set(key, [c[0], c[6]]);
      return key;
    };
    const paths = lines.map(({ edge, curve, dash }) => (
      <path key={edge.id} d={pathOf(curve)} stroke={`url(#${hatch}-${spanOf(curve).replace(/[^\d-]/g, "_")})`} strokeDasharray={dash.length ? dash.join(" ") : undefined} />
    ));
    return (
      <>
        <defs>
          {[...spans].map(([key, [x0, x1]]) => (
            <linearGradient key={key} id={`${hatch}-${key.replace(/[^\d-]/g, "_")}`} gradientUnits="userSpaceOnUse" x1={x0} y1={0} x2={x1} y2={0}>
              <stop offset={0} style={{ stopColor: "var(--muted)", stopOpacity: strong }} />
              <stop offset={0.35} style={{ stopColor: "var(--muted)", stopOpacity: middle }} />
              <stop offset={0.65} style={{ stopColor: "var(--muted)", stopOpacity: middle }} />
              <stop offset={1} style={{ stopColor: "var(--muted)", stopOpacity: strong }} />
            </linearGradient>
          ))}
        </defs>
        {paths}
      </>
    );
  }, [lines, hatch, strong, middle]);
  // What is selected, above all lines.
  const litLines = useMemo(() => {
    if (!light) return null;
    return lines.flatMap(({ edge, curve, dash }) => {
      const sel = !!active && same(active, edge);
      const cls = sel ? "sel" : light.edges.has(edge.id) ? "on" : light.other?.has(edge.id) ? "other" : null;
      return cls ? [<path key={edge.id} className={cls} d={pathOf(curve)} strokeDasharray={dash.length ? dash.join(" ") : undefined} />] : [];
    });
  }, [lines, light, active]);

  // Lines can be pointed at only while something is selected, and only its:
  // of all of them, looking for the one at the pointer is slow.
  const pickable = useMemo(() => (fixed ? lines.filter(({ edge }) => fixed.edges.has(edge.id) || !!fixed.other?.has(edge.id)) : []), [lines, fixed]);
  const lineUnder = (ev: MouseEvent) => {
    if (pickable.length === 0 || (ev.target as Element).closest(".im-node, .im-zoom")) return null;
    const r = outer.current!.getBoundingClientRect();
    const c = current();
    const [mx, my] = [(ev.clientX - r.left - c.dx) / c.k, (ev.clientY - r.top - c.dy) / c.k];
    return lineAt(pickable, mx, my, NEAR / c.k, () => true);
  };
  const point = (ev: MouseEvent) => {
    if (from.current?.moved || (ev.target as Element).closest(".im-node")) return;
    if (pickable.length === 0) {
      if (hovered && isEdge(hovered)) setHovered(null);
      return;
    }
    const e = lineUnder(ev);
    if (e !== hovered && (e || (hovered && isEdge(hovered)))) setHovered(e);
    if (e) pointer.point(ev, { title: `${base(name(e.from))} includes ${base(name(e.to))}`, text: about(e) });
    else if (pointer.at) pointer.leave();
  };
  const clickLine = (ev: MouseEvent) => {
    const e = lineUnder(ev);
    if (e) click(e);
  };

  // The map moves under the view as it is dragged; a drag is no click.
  const [dragging, setDragging] = useState(false);
  const from = useRef<{ x: number; y: number; view: View; moved: boolean } | null>(null);
  const drag = {
    down: (ev: PointerEvent) => {
      if (ev.button !== 0 || (ev.target as Element).closest(".im-zoom")) return;
      from.current = { x: ev.clientX, y: ev.clientY, view: current(), moved: false };
    },
    move: (ev: PointerEvent) => {
      const f = from.current;
      if (!f) return;
      const [mx, my] = [ev.clientX - f.x, ev.clientY - f.y];
      if (!f.moved && Math.hypot(mx, my) < 4) return;
      if (!f.moved) {
        f.moved = true;
        setDragging(true);
        outer.current?.setPointerCapture(ev.pointerId);
        leave();
      }
      move({ ...f.view, dx: f.view.dx + mx, dy: f.view.dy + my });
    },
    up: (ev: PointerEvent) => {
      if (outer.current?.hasPointerCapture(ev.pointerId)) outer.current.releasePointerCapture(ev.pointerId);
      setDragging(false);
      if (from.current?.moved) stop();
      // The click that ends a drag comes after this.
      setTimeout(() => (from.current = null));
    },
    click: (ev: MouseEvent) => {
      if (from.current?.moved) ev.stopPropagation();
    },
  };
  // The wheel zooms, at the pointer, as on maps (a pinch is the wheel with Ctrl).
  useEffect(() => {
    const el = outer.current;
    if (!el) return;
    const wheel = (ev: WheelEvent) => {
      ev.preventDefault();
      const r = el.getBoundingClientRect();
      // Lines or pixels, by what the device tells.
      const by = ev.deltaMode === 1 ? ev.deltaY * 20 : ev.deltaY;
      zoom(Math.exp(-by / (ev.ctrlKey ? 100 : 400)), ev.clientX - r.left, ev.clientY - r.top, false);
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [room, height, layout]);

  const named = v.k >= NAMED;
  const letters = Math.floor((WIDE - 10) / LETTER);
  const boxes = useMemo(
    () =>
      [...graph.nodes.values()].map((n) => (
        <g
          key={n.file}
          transform={`translate(${x(n.column)} ${layout.y.get(n)})`}
          className={"im-node " + n.kind + (!light || light.nodes.has(n.file) ? "" : " dim") + (active && same(active, n) ? " sel" : "") + (n.file === focus ? " focus" : "")}
          onMouseEnter={() => !from.current?.moved && setHovered(n)}
          onMouseLeave={leave}
          onMouseMove={(ev) => !from.current?.moved && pointer.point(ev, { title: name(n), text: what(n) })}
          onClick={() => click(n)}
        >
          <rect className="ground" x={-1} y={-1} width={WIDE + 2} height={BOX + 2} rx={4} />
          <rect className="box" width={WIDE} height={BOX} rx={3} />
          <rect className="fill" width={Math.max(WIDE * share(n), 2)} height={BOX} rx={3} style={{ "--strength": `${FAINT + (100 - FAINT) * share(n)}%` } as CSSProperties} />
          {n.kind !== "source" && <rect className="over" width={Math.max(WIDE * share(n), 2)} height={BOX} rx={3} fill={`url(#${hatch})`} />}
          {named && (
            <text className="im-label" x={5} y={12}>
              {cut(short(m, n.file), letters)}
            </text>
          )}
        </g>
      )),
    [graph, layout, light, active, selected, focus, hatch, named],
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
      <div
        ref={outer}
        className={"im-view" + (dragging ? " dragging" : "")}
        style={{ height }}
        onMouseLeave={leave}
        onPointerDown={drag.down}
        onPointerMove={drag.move}
        onPointerUp={drag.up}
        onPointerCancel={drag.up}
        onClickCapture={drag.click}
      >
        <div ref={pane} className="im-pane">
          <svg
            width={layout.width * v.k}
            height={layout.height * v.k}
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
            <g transform={`scale(${v.k})`}>
              <g className={"im-lines" + (light ? " dim" : "")}>{allLines}</g>
              <g className="im-lit">{litLines}</g>
              {layout.columns.map((list, c) => {
                const kind = list[0]?.kind;
                return kind && layout.columns[c - 1]?.[0]?.kind !== kind ? (
                  <text key={c} className="im-head" x={x(c)} y={12}>
                    {KINDS[kind]}
                  </text>
                ) : null;
              })}
              {boxes}
            </g>
          </svg>
        </div>
        <div className="im-zoom">
          <button onClick={() => zoom(1.5)} title="Zoom in (or the wheel, or a pinch)">+</button>
          <button onClick={() => zoom(1 / 1.5)} title="Zoom out">−</button>
          <button
            onClick={() => {
              move(fit());
              stop();
            }}
            title="All of the map"
          >
            All
          </button>
        </div>
        {pointer.at && (
          <Tooltip at={pointer.at} width={room} title={pointer.at.of.title}>
            <div>{pointer.at.of.text}</div>
          </Tooltip>
        )}
      </div>
      <p className="im-hint muted">Drag to move; zoom with the wheel, a pinch or the buttons. Names show when the boxes are large enough.</p>
    </div>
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
function Selected(p: {
  m: Model;
  target: Target;
  light: Highlight;
  edges: MapEdge[];
  single: boolean;
  focus?: Sid;
  onClose: () => void;
}) {
  const { m, target, light, edges, single, focus, onClose } = p;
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
