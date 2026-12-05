// SPDX-License-Identifier: Apache-2.0
//
// Includes from units' sources on the left, through project headers, to
// headers from outside on the right, laid out once, in columns by the longest
// way from a source, so that every include goes to the right. It is a map: a
// view moves over it as it is dragged, and zooms with the wheel at the
// pointer; names are shown as on a map, the heaviest first, more the nearer. Lines are
// drawn with WebGL for every view; boxes as SVG above them, on a layer that
// moving the map only moves, drawn anew when it zooms.
// Boxes are filled by their time, the more the stronger, by phase as elsewhere
// (preprocessing, parsing, then optimization); their ground tells the kind of file.
// Those of headers are hatched: they overlap, as headers include the same files. A file that is
// selected shows the paths through it; on a file's page, a second one how it comes in through that file or leads to it.

import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type PointerEvent } from "react";
import { highlightNode, pairOf, type Highlight, type IncludeMap as Graph, type MapEdge, type MapFiles, type MapNode } from "../data/includeMap";
import type { Sid } from "../data/includeMap";
import { dur, pathParts, plural } from "../format";
import { Tooltip, usePointer, useWidth } from "./hooks";
import { LineLayer, type Curve, type LineLook } from "./lineLayer";
import { Fact, Name, SelectionBar } from "./ui";

const ROW = 26;
const BOX = 21;
/** A box's width, and the room from a column to the next. */
const WIDE = 170;
const STEP = 220;
/** About how wide a letter of a name is. */
const LETTER = 6.2;
/** The height of the view, at most. */
const VIEW = 600;
const HEAD = 6;
/** The least of its color a fill has, in percent. */
const FAINT = 35;
/** How far it zooms. */
const ZOOM = [0.04, 2] as const;
/**
 * Names in tiers, as cities on a map: how many headers (the heaviest first)
 * each has, its size and weight, and about how wide a letter is; the rest
 * are of the last.
 */
const TIERS = [
  { count: 5, size: 15, letter: 9, name: "major" },
  { count: 15, size: 12.5, letter: 7.3, name: "middle" },
  { count: Infinity, size: 11, letter: LETTER, name: "minor" },
] as const;
type Tier = (typeof TIERS)[number];
/** How many names show with all of the map, and the zoom from which all can. */
const FIRST = 20;
const ALL_NAMED = 0.8;
/** How much of a name's height is kept clear of others: names may overlap a little up and down. */
const OVERLAP = 0.75;
/** How wide the outline of a name is on the screen, to read it over lines. */
const HALO = 5;
/** How wide a box is on the screen (but its margins) when names are cut to it. */
const WIDE_ENOUGH = 80;


/** Where the view is: a point of the map at (x, y) on the screen is at (x, y) * k + (dx, dy). */
interface View {
  dx: number;
  dy: number;
  k: number;
}



/** Two files selected together, and how one comes in through the other (none when neither leads to the other). */
interface Pair {
  a: MapNode;
  b: MapNode;
  paths: ReturnType<typeof pairOf>;
}
type Target = MapNode | Pair;
const isPair = (t: Target): t is Pair => "paths" in t;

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
const shortNames = new WeakMap<MapFiles, Map<Sid, string>>();
function short(m: MapFiles, file: Sid): string {
  let names = shortNames.get(m);
  if (!names) {
    names = new Map();
    shortNames.set(m, names);
    const files = m.all();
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
  // A file from outside as the project includes it: <vector>.
  const spelled = m.fileName(file);
  if (spelled.startsWith("<")) return spelled;
  return names.get(file) ?? fileLabel(m, file, true);
}

/** A file as told: one from outside as the project includes it (<vector>), others by their path or (`short`) their name. */
function fileLabel(m: MapFiles, file: Sid, short = false): string {
  const spelled = m.fileName(file);
  if (spelled.startsWith("<")) return spelled;
  return short ? base(m.str(file)) : m.str(file);
}

/**
 * A rectangle whose sides (left, top, right, bottom) are each a + d / k on
 * the map at zoom k: a on the map, d in pixels on the screen.
 */
type Rect = [number, number, number, number, number, number, number, number];

/** The rectangle of a name of a size (on the screen) on a box at (bx, by): from its left end, across its middle. */
function rectOf(bx: number, by: number, w: number, h: number): Rect {
  const middle = by + BOX / 2;
  return [bx, 0, middle, -h / 2, bx, w, middle, h / 2];
}

/**
 * The zooms between which two rectangles overlap: (lo, hi), empty when
 * lo >= hi. Each of the four conditions of overlapping, one's near side
 * before the other's far side, is p + q / k < 0, which holds for zooms below
 * or above a bound.
 */
function overlapping(a: Rect, b: Rect): [number, number] {
  let [lo, hi] = [0, Infinity];
  const conditions = [
    [a[0] - b[4], a[1] - b[5]],
    [b[0] - a[4], b[1] - a[5]],
    [a[2] - b[6], a[3] - b[7]],
    [b[2] - a[6], b[3] - a[7]],
  ];
  for (const [p, q] of conditions) {
    if (p === 0) {
      if (q >= 0) return [0, 0];
    } else if (p > 0) {
      // Below -q / p, if that is above 0.
      if (q >= 0) return [0, 0];
      hi = Math.min(hi, -q / p);
    } else if (q > 0) {
      // Above q / -p.
      lo = Math.max(lo, q / -p);
    }
  }
  return lo < hi ? [lo, hi] : [0, 0];
}


const same = (a: Target | null, b: Target) => {
  if (!a || isPair(a) !== isPair(b)) return false;
  if (isPair(a)) return a.a === (b as Pair).a && a.b === (b as Pair).b;
  return a.file === (b as MapNode).file;
};
const clamp = (k: number) => Math.min(ZOOM[1], Math.max(ZOOM[0], k));

interface Props {
  m: MapFiles;
  graph: Graph;
  /** The file the graph is about, the page's: shown as where one is. */
  focus?: Sid;
  /** It is of one unit. */
  single?: boolean;
}

export function IncludeMap({ m, graph, focus, single = false }: Props) {
  const [outer, room] = useWidth(1150);
  const pointer = usePointer<{ title: string; text: string }>(outer);
  const hatch = "im" + useId().replace(/\W/g, "");
  // The file under the pointer.
  const [under, setUnder] = useState<MapNode | null>(null);
  const [selected, setSelected] = useState<Target | null>(null);

  const layout = useMemo(() => {
    // In the server's order (it lays the map out).
    const columns: MapNode[][] = Array.from({ length: graph.columns }, () => []);
    for (const n of graph.nodes.values()) columns[n.column].push(n);
    for (const list of columns) list.sort((a, b) => a.row - b.row);
    const rows = Math.max(...columns.map((l) => l.length));
    const y = new Map<MapNode, number>();
    columns.forEach((list) => {
      const top = HEAD + ((rows - list.length) / 2) * ROW;
      list.forEach((n, i) => y.set(n, top + i * ROW));
    });
    const most = (of: (n: MapNode) => boolean) => Math.max(1, ...[...graph.nodes.values()].filter(of).map((n) => n.value));
    const headers = most((n) => n.kind !== "source");
    const width = (graph.columns - 1) * STEP + WIDE;
    return { columns, y, width, height: HEAD + rows * ROW + 4, max: { source: most((n) => n.kind === "source"), project: headers, external: headers } };
  }, [graph]);
  const x = (c: number) => c * STEP;
  const share = (n: MapNode) => n.value / layout.max[n.kind];

  // The view: as tall as the map at its size, up to VIEW.
  // Or as large as the window, the map on its own.
  const [full, setFull] = useState(false);
  const [legend, setLegend] = useLegendOpen();
  const count = useMemo(() => {
    const c = { units: 0, project: 0, external: 0 };
    for (const n of graph.nodes.values()) c[n.kind === "source" ? "units" : n.kind === "project" ? "project" : "external"]++;
    return c;
  }, [graph]);
  const [fullHeight, setFullHeight] = useState(VIEW);
  useLayoutEffect(() => {
    const el = outer.current;
    if (!full || !el) return;
    const ro = new ResizeObserver(() => setFullHeight(el.clientHeight));
    ro.observe(el);
    const key = (e: KeyboardEvent) => e.key === "Escape" && setFull(false);
    window.addEventListener("keydown", key);
    const before = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    return () => {
      ro.disconnect();
      window.removeEventListener("keydown", key);
      document.body.style.overflow = before;
    };
  }, [full]);
  const height = full ? fullHeight : Math.min(VIEW, layout.height);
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
  // The middle of the view stays where it is when the view changes its size.
  const sized = useRef<{ room: number; height: number } | null>(null);
  useLayoutEffect(() => {
    const was = sized.current;
    sized.current = { room, height };
    if (!was || !view || (was.room === room && was.height === height)) return;
    setView((w) => w && { ...w, dx: w.dx + (room - was.room) / 2, dy: w.dy + (height - was.height) / 2 });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [room, height]);
  // Lines are drawn anew by WebGL for every view. Boxes are drawn at a zoom,
  // on a layer that moving the map only moves, by CSS: it is drawn anew when
  // it zooms.
  const now = useRef(v);
  now.current = v;
  const live = useRef<View | null>(null);
  const pane = useRef<HTMLDivElement>(null);
  const current = () => live.current ?? now.current;
  /** Moves the map, not rendering, until it is set. */
  const move = (n: View) => {
    live.current = n;
    if (pane.current) pane.current.style.transform = `translate(${n.dx}px, ${n.dy}px)`;
    paint(n);
  };
  /** Zooms by a factor, keeping a point of the view (its middle, if not told) where it is. */
  const zoom = (by: number, px = room / 2, py = height / 2) =>
    setView((was) => {
      const w = live.current ?? was ?? fit();
      const k = clamp(w.k * by);
      return { k, dx: px - ((px - w.dx) * k) / w.k, dy: py - ((py - w.dy) * k) / w.k };
    });
  useLayoutEffect(() => {
    live.current = null;
    paint(v);
  }, [v.dx, v.dy, v.k]);

  const show = (t: Target | null): Highlight | null => {
    if (!t) return null;
    if (isPair(t)) return t.paths?.light ?? { nodes: new Set([t.a.file, t.b.file]), edges: new Set() };
    return highlightNode(graph, t);
  };
  const name = (n: MapNode) => fileLabel(m, n.file);
  // On a page of a file, that file is the first selected, always: a click selects a second one connected to it, the
  // include between them or the paths from one to the other, and the pointer shows what it would. Elsewhere a click
  // selects a file.
  const first = focus === undefined ? null : graph.nodes.get(focus) ?? null;
  const pairing = !!first;
  const select = (t: Target | null) => setSelected(t);
  const connected = useMemo(() => (first ? highlightNode(graph, first).nodes : null), [graph, first]);
  const pairs = (n: MapNode) => !!first && n !== first && !!connected?.has(n.file);
  // How one comes in through the other, whether an include joins them or files between.
  // As of the page's file: its map has all paths through it.
  const pairWith = (a: MapNode, b: MapNode): Target => ({ a, b, paths: pairOf(graph, a, b, first ?? undefined) });
  const hovered = useMemo((): Target | null => {
    if (!under) return null;
    if (!pairing) return under;
    return pairs(under) ? pairWith(first!, under) : null;
  }, [graph, under, pairing, first, connected]);
  const active = hovered ?? selected;
  const light = useMemo(() => show(active), [graph, active]);
  const fixed = useMemo(() => show(selected), [graph, selected]);

  // What clicking a file would select, and its time.
  const pairTip = (n: MapNode) => {
    if (!pairs(n)) return { title: fileLabel(m, n.file, true), text: `Not connected to ${fileLabel(m, first!.file, true)}` };
    const t = pairWith(first!, n);
    const [a, b] = isPair(t) && t.paths ? [t.paths.above, t.paths.below] : [first!, n];
    const verb = graph.edges.some((e) => e.from === a && e.to === b) ? "includes" : "leads to";
    return { title: `${fileLabel(m, a.file, true)} ${verb} ${fileLabel(m, b.file, true)}`, text: what(n) };
  };
  const leave = () => {
    setUnder(null);
    pointer.leave();
  };
  const click = (n: MapNode) => {
    if (!pairing) return select(same(selected, n) ? null : n);
    if (!pairs(n)) return;
    const t = pairWith(first!, n);
    select(same(selected, t) ? null : t);
  };
  const what = (n: MapNode) =>
    n.kind === "source"
      ? `${dur(n.value)} compiling` + (single ? "" : ` in ${plural(n.units.size, "unit")}`)
      : `${dur(n.value)} with includes` + (single ? "" : `, in ${plural(n.units.size, "unit")}`);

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
    return graph.edges.map((edge) => ({ edge, curve: curve(edge), dash: edge.read.size === 0 ? [6, 3] : [] }));
  }, [graph, layout]);
  const part = single || focus !== undefined;
  // The lines, drawn with WebGL below the boxes for every view: faint, the
  // more in the middle, so that what they connect is told at their ends;
  // dimmer while something is lit, which is drawn above them.
  const canvas = useRef<HTMLCanvasElement>(null);
  const layer = useRef<LineLayer | null>(null);
  const looks = useRef<[string, LineLook][]>([]);
  const frame = useRef(0);
  const size = useRef({ room, height });
  size.current = { room, height };
  const paint = (n: View) => {
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => layer.current?.draw(size.current.room, size.current.height, n, looks.current));
  };
  useLayoutEffect(() => {
    layer.current = canvas.current && LineLayer.on(canvas.current, () => paint(current()));
    return () => {
      cancelAnimationFrame(frame.current);
      layer.current?.dispose();
      layer.current = null;
    };
  }, []);
  useLayoutEffect(() => {
    layer.current?.set("all", lines.map(({ curve, dash }) => ({ curve, dashed: dash.length > 0 })));
  }, [lines]);
  useLayoutEffect(() => {
    const of = (pick: (e: MapEdge) => boolean) => lines.filter(({ edge }) => pick(edge)).map(({ curve, dash }) => ({ curve, dashed: dash.length > 0 }));
    layer.current?.set("on", light ? of((e) => light.edges.has(e.id)) : []);
    layer.current?.set("other", light ? of((e) => !light.edges.has(e.id) && !!light.other?.has(e.id)) : []);
    const [strong, middle] = part ? [0.6, 0.15] : [0.3, 0.075];
    looks.current = [
      // While something is lit, the rest far back, so that what is lit stands out.
      ["all", { color: "var(--muted)", alpha: light ? (part ? 0.06 : 0.08) : 1, fade: [strong, middle], width: 1.2 }],
      // In a color of their own, not of the phases that fill the boxes.
      // The paths through what is selected wider than the others.
      ["on", { color: "var(--path)", alpha: part ? 0.5 : 0.42, width: 1.7 }],
      ["other", { color: "var(--path-other)", alpha: 0.6, width: 1 }],
    ];
    paint(current());
  }, [lines, light, active, part, room, height]);

  // The map moves under the view as it is dragged; a drag is no click.
  const [dragging, setDragging] = useState(false);
  const from = useRef<{ x: number; y: number; view: View; moved: boolean } | null>(null);
  const drag = {
    down: (ev: PointerEvent) => {
      if (ev.button !== 0 || (ev.target as Element).closest(".im-zoom, .im-legend")) return;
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
      if (live.current) setView(live.current);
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
      zoom(Math.exp(-by / (ev.ctrlKey ? 100 : 400)), ev.clientX - r.left, ev.clientY - r.top);
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [room, height, layout]);

  // Names as on a map: as large on the screen at any zoom, larger and bolder
  // for the heaviest headers, in tiers, each on its box from its left end. A name shows
  // from a zoom by its rank (the lighter, the nearer one has to be: towns
  // show after cities, about as many on a screen at any zoom), and not
  // before it is clear of every name before it that would overlap it once
  // that shows. So zooming in only
  // adds names, and a zoom shows the same names however it was reached.
  // Names may overlap a little. Zoomed out, a box with its name shows
  // stronger, so that it is told whose the name is; from ALL_NAMED all have
  // names, cut to their boxes once those are wide enough.
  const kFit = fit().k;
  const fromZoom = useMemo(() => {
    // Headers, the heaviest with includes first (what a map tells is what
    // comes in by them); then units, the heaviest first.
    const headers = [...graph.nodes.values()].filter((n) => n.kind !== "source").sort((a, b) => b.value - a.value);
    const units = [...graph.nodes.values()].filter((n) => n.kind === "source").sort((a, b) => b.value - a.value);
    // The page's file first, whatever its weight: it is where one is.
    const order = [...headers, ...units].sort((a, b) => Number(b.file === focus) - Number(a.file === focus));
    const tierOf = new Map<MapNode, Tier>();
    let at = 0;
    for (const tier of TIERS.slice(0, -1)) for (const n of headers.slice(at, (at += tier.count))) tierOf.set(n, tier);
    const placed: { n: MapNode; tier: Tier; from: number; r: Rect }[] = [];
    order.forEach((n, rank) => {
      const tier = n.file === focus ? TIERS[0] : tierOf.get(n) ?? TIERS[TIERS.length - 1];
      const { size, letter } = tier;
      // Names may overlap a little up and down; side by side they would read as one.
      const [w, h] = [short(m, n.file).length * letter + 10, size * 1.6 * OVERLAP];
      const r = rectOf(x(n.column), layout.y.get(n)!, w, h);
      let from = n.file === focus ? 0 : Math.min(ALL_NAMED, kFit * Math.sqrt((rank + 1) / FIRST));
      for (const o of placed) {
        const [lo, hi] = overlapping(r, o.r);
        // It would overlap the other while that shows: not before they are apart.
        if (hi > Math.max(lo, o.from)) from = Math.max(from, hi);
      }
      placed.push({ n, tier, from, r });
    });
    return placed;
  }, [graph, layout, kFit, focus]);
  const inBoxes = v.k >= ALL_NAMED;
  // The files selected, as a pin on a map: named at any zoom (but the page's, which is where one is).
  const chosen = useMemo(() => {
    const files = !selected ? [] : isPair(selected) ? [selected.a, selected.b] : [selected];
    return new Set(files.map((n) => n.file).filter((f) => f !== focus));
  }, [selected, focus]);
  const labeled = useMemo(
    () => new Set(fromZoom.filter((b) => inBoxes || v.k >= b.from || chosen.has(b.n.file)).map((b) => b.n)),
    [fromZoom, v.k, inBoxes, chosen],
  );
  const places = useMemo(() => {
    const k = v.k;
    const room = WIDE * k - 10;
    // Those selected last, above the others.
    return fromZoom
      .filter((b) => labeled.has(b.n))
      .sort((a, b) => Number(chosen.has(a.n.file)) - Number(chosen.has(b.n.file)))
      .map(({ n, tier }) => {
        const { size, letter } = tier;
        const full = short(m, n.file);
        const text = room >= WIDE_ENOUGH ? cut(full, Math.floor(room / letter)) : full;
        const [tx, ty] = [x(n.column) + 5 / k, layout.y.get(n)! + BOX / 2 + (size * 0.36) / k];
        return (
          <text
            key={n.file}
            data-file={n.file}
            className={"im-place " + tier.name + (n.file === focus ? " here" : chosen.has(n.file) ? " chosen" : "") + (light && !light.nodes.has(n.file) ? " dim" : "")}
            x={tx}
            y={ty}
            style={{ fontSize: size / k, strokeWidth: HALO / k }}
          >
            {text}
          </text>
        );
      });
  }, [fromZoom, labeled, v.k, light, chosen]);
  const boxes = useMemo(
    () =>
      [...graph.nodes.values()].map((n) => (
        <g
          key={n.file}
          transform={`translate(${x(n.column)} ${layout.y.get(n)})`}
          className={"im-node " + n.kind + (!light ? "" : light.nodes.has(n.file) ? " lit" : " dim") + (active && same(active, n) ? " sel" : "") + (n.file === focus ? " focus" : chosen.has(n.file) ? " chosen" : "") + (!inBoxes && labeled.has(n) ? " named" : "") + (pairing && !pairs(n) ? " inert" : "")}
          onMouseEnter={() => !from.current?.moved && setUnder(n)}
          onMouseLeave={leave}
          onMouseMove={(ev) => !from.current?.moved && pointer.point(ev, pairing ? pairTip(n) : { title: name(n), text: what(n) })}
          onClick={() => click(n)}
        >
          {n.file === focus && <rect className="here" x={-6} y={-6} width={WIDE + 12} height={BOX + 12} rx={8} />}
          {chosen.has(n.file) && <rect className="pin" x={-6} y={-6} width={WIDE + 12} height={BOX + 12} rx={8} />}
          {light && light.nodes.has(n.file) && n.file !== focus && !chosen.has(n.file) && <rect className={"on-path" + (light.otherNodes?.has(n.file) ? " other" : "")} x={-4} y={-4} width={WIDE + 8} height={BOX + 8} rx={6} />}
          <rect className="ground" x={-1} y={-1} width={WIDE + 2} height={BOX + 2} rx={4} />
          <rect className="box" width={WIDE} height={BOX} rx={3} />
          <rect className="fill" width={Math.max(WIDE * share(n), 2)} height={BOX} rx={3} style={{ "--strength": `${FAINT + (100 - FAINT) * share(n)}%` } as CSSProperties} />
          {n.preprocess > 0 && (
            <rect className="fill pre" width={Math.max(WIDE * share(n), 2) * (n.preprocess / n.value)} height={BOX} rx={3} style={{ "--strength": `${FAINT + (100 - FAINT) * share(n)}%` } as CSSProperties} />
          )}
          {n.optimization > 0 && (
            <rect className="fill optimization" x={Math.max(WIDE * share(n), 2) * (1 - n.optimization / n.value)} width={Math.max(WIDE * share(n), 2) * (n.optimization / n.value)} height={BOX} rx={3} style={{ "--strength": `${FAINT + (100 - FAINT) * share(n)}%` } as CSSProperties} />
          )}
          {n.kind !== "source" && <rect className="over" width={Math.max(WIDE * share(n), 2)} height={BOX} rx={3} fill={`url(#${hatch})`} />}
          {n.kind !== "project" && <rect className="mark" x={-6} width={3} height={BOX} rx={1} />}
        </g>
      )),
    [graph, layout, light, active, selected, focus, hatch, labeled, inBoxes, pairing, first, connected, chosen],
  );
  return (
    <div className={"include-map" + (part ? " part" : "") + (full ? " full" : "")}>
      {selected && fixed ? (
        <Selected m={m} target={selected} light={fixed} edges={graph.edges} single={single} focus={focus} onClose={() => select(null)} />
      ) : (
        <SelectionBar name="all files">
          {!single && <Fact value={count.units} label={count.units === 1 ? "unit" : "units"} />}
          <Fact value={count.project} label={count.project === 1 ? "project header" : "project headers"} />
          <Fact value={count.external} label={count.external === 1 ? "header from outside" : "headers from outside"} />
          <Fact value={graph.edges.length} label={graph.edges.length === 1 ? "include" : "includes"} title="Includes between the files on the map" />
        </SelectionBar>
      )}
      <div
        ref={outer}
        className={"im-view" + (dragging ? " dragging" : "")}
        style={full ? undefined : { height }}
        onMouseLeave={leave}
        onPointerDown={drag.down}
        onPointerMove={drag.move}
        onPointerUp={drag.up}
        onPointerCancel={drag.up}
        onClickCapture={drag.click}
      >
        <canvas ref={canvas} className="im-lines" style={{ width: room, height }} />
        <div ref={pane} className="im-pane" style={{ transform: `translate(${v.dx}px, ${v.dy}px)` }}>
          <svg
            width={layout.width * v.k}
            height={layout.height * v.k}
            role="img"
            aria-label="Includes of the project"
          >
            <defs>
              <pattern id={hatch} className="im-hatch" width="5" height="5" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
                <line x1="0" y1="0" x2="0" y2="5" />
              </pattern>
            </defs>
            <g transform={`scale(${v.k})`}>
              {boxes}
              {places}
            </g>
          </svg>
        </div>
        <div className="im-zoom">
          <IconButton icon="in" onClick={() => zoom(1.5)} label="Zoom in (or the wheel, or a pinch)" />
          <IconButton icon="out" onClick={() => zoom(1 / 1.5)} label="Zoom out" />
          <IconButton icon="all" onClick={() => setView(fit())} label="All of the map" />
          <IconButton icon={full ? "back" : "full"} onClick={() => setFull(!full)} label={full ? "Back into the page (Esc)" : "As large as the window"} />
          <IconButton icon="legend" onClick={() => setLegend(!legend)} label={legend ? "Hide the legend" : "Show the legend"} pressed={legend} />
        </div>
        {legend && <Legend single={single} pairs={focus !== undefined} />}
        {pointer.at && (
          <Tooltip at={pointer.at} width={room} title={pointer.at.of.title}>
            <div>{pointer.at.of.text}</div>
          </Tooltip>
        )}
      </div>
    </div>
  );
}

/** The strokes of the map's icons, in a 16 by 16 box. */
const ICONS = {
  in: "M8 3v10M3 8h10",
  out: "M3 8h10",
  // Corners of a frame: all of it in view.
  all: "M2 5.5V2h3.5M10.5 2H14v3.5M14 10.5V14h-3.5M5.5 14H2v-3.5",
  // Out to the corners, and back in.
  full: "M9.5 2H14v4.5M14 2L9 7M6.5 14H2V9.5M2 14l5-5",
  back: "M9 2.5V7h4.5M9 7l5-5M7 13.5V9H2.5M7 9l-5 5",
  // Swatches and what they are.
  legend: "M2 4h2.5M7 4h7M2 8h2.5M7 8h7M2 12h2.5M7 12h7",
};

/** Whether the legend is open, as the viewer left it (open at first). */
function useLegendOpen(): [boolean, (open: boolean) => void] {
  const KEY = "gnumonic.map-legend";
  const [open, setOpen] = useState(() => {
    try {
      return localStorage.getItem(KEY) !== "closed";
    } catch {
      return true;
    }
  });
  const set = (open: boolean) => {
    setOpen(open);
    try {
      localStorage.setItem(KEY, open ? "open" : "closed");
    } catch {
      // Kept for this page only.
    }
  };
  return [open, set];
}

function IconButton({ icon, onClick, label, pressed }: { icon: keyof typeof ICONS; onClick: () => void; label: string; pressed?: boolean }) {
  return (
    <button onClick={onClick} title={label} aria-label={label} aria-pressed={pressed} className={pressed ? "on" : undefined}>
      <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
        <path d={ICONS[icon]} />
      </svg>
    </button>
  );
}

/** What the map shows, by what it is drawn with: the boxes' fill, the includes' lines; what a file is, its column tells. */
function Legend({ single, pairs }: { single: boolean; pairs: boolean }) {
  const all = single ? "" : ", in all units";
  return (
    <div className="im-legend">
      <span className="im-legend-set">
        <span className="im-legend-group">Files</span>
        <span title="A unit's source: compiling the unit; in the column on the left">
          <i className="im-mark source" /> unit
        </span>
        <span title="A header from outside of the project, named as the project includes it; in the column on the right">
          <i className="im-mark external" /> &lt;from outside&gt;
        </span>
      </span>
      <span className="im-legend-set">
        <span className="im-legend-group">Time</span>
        <span title={"Preprocessing: reading the files, of a header it and all it includes" + all + "; of a unit, all it reads"}>
          <i className="im-swatch pre" /> preprocessing
        </span>
        <span title={"Parsing: of a header, its and its includes' functions' bodies and what they declare" + all + ", partly estimated from samples; of a unit, compiling it but preprocessing and the optimization phases"}>
          <i className="im-swatch parse" /> parsing
        </span>
        <span title={"Optimizing the functions defined in the files, but templates' instances, which are where they are requested first" + all + "; of a unit, its optimization phases"}>
          <i className="im-swatch optimization" /> optimization
        </span>
        <span title="A header's time is that of the files it includes too, which other headers include as well: the times of boxes overlap, and do not add up">
          <i className="im-swatch overlap" /> overlapping
        </span>
      </span>
      <span className="im-legend-set">
        <span className="im-legend-group">Includes</span>
        <span title={single ? "The include read the file" : "The include read the file in some unit"}>
          <i className="im-sample" /> read
        </span>
        <span title={single ? "The file was already read" : "In no unit did the include read the file: it was already read"}>
          <i className="im-sample skipped" /> already read
        </span>
        {pairs && (
          <>
            <span title="With a file above it selected: the paths from the units' sources through that one to this page's file. With a file below it: the paths from this page's file through that one, and what that one leads to">
              <i className="im-sample path" /> through it
            </span>
            <span title="With a file above it selected: the paths from the units' sources to this page's file that do not go through that one. With a file below it: the paths from this page's file to what that one leads to that do not go through it">
              <i className="im-sample other" /> other paths
            </span>
          </>
        )}
      </span>
    </div>
  );
}

/** What is selected: its name and pages, and what is known of it. */
function Selected(p: {
  m: MapFiles;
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
    const of = here(n) ? [] : m.pages(n);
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
        const of = m.pages(n);
        return (of.length > 1 ? of : []).map((p) => (
          <a key={p.to} href={p.to} title={`Open the page of ${m.str(n.file)}`}>
            {p.label}
          </a>
        ));
      });
  if (isPair(target)) {
    const { a, b, paths } = target;
    const [above, below] = paths ? [paths.above, paths.below] : [a, b];
    const direct = paths ? edges.find((e) => e.from === above && e.to === below) : undefined;
    const name = (
      <>
        {named(above, fileLabel(m, above.file, true))} <span className="muted">{!paths ? "and" : direct ? "includes" : "leads to"}</span> {named(below, fileLabel(m, below.file, true))}
      </>
    );
    return (
      <SelectionBar kind="paths" name={name} mono links={pages([above, below])} onClose={onClose}>
        {paths ? (
          <>
            {!single && <Fact value={paths.units} label={paths.units === 1 ? "unit" : "units"} title={`Units in which ${m.str(above.file)} leads to ${m.str(below.file)} along includes`} />}
            <Fact value={light.edges.size} label={light.edges.size === 1 ? "include" : "includes"} title={below.file === focus ? `Includes on the paths from the units' sources through ${fileLabel(m, above.file, true)} to ${fileLabel(m, below.file, true)}` : `Includes on the paths from ${fileLabel(m, above.file, true)} through ${fileLabel(m, below.file, true)}, and from that on`} />
            {light.other && below.file === focus && (() => {
              const outside = below.kind === "external" ? "; headers from outside can lead to it as well, which is not shown" : "";
              const others = `Includes that do not go through ${fileLabel(m, above.file, true)} lead to ${fileLabel(m, below.file, true)} too, in these units` + outside;
              const none = `Only through ${fileLabel(m, above.file, true)} does ${fileLabel(m, below.file, true)} come in, in these units` + outside;
              const other = light.otherUnits ?? 0;
              return single ? (
                <Fact value={other ? "other" : "no other"} label="paths to it" title={other ? others : none} kind={other ? "other" : undefined} />
              ) : (
                <>
                  <Fact value={other} label="other paths" title={others} kind="other" />
                  <Fact value={paths.units - other} label="no other path" title={none} />
                </>
              );
            })()}
            {light.other && above.file === focus && (() => {
              const through = [...light.nodes].filter((f) => f !== above.file && !light.otherNodes?.has(f)).length;
              const also = light.alsoOtherwise?.size ?? 0;
              return (
                <>
                  <Fact value={through} label={through === 1 ? "file through it" : "files through it"} title={`Files ${fileLabel(m, above.file, true)} brings in through ${fileLabel(m, below.file, true)}, itself among them, in these units`} />
                  <Fact value={also} label="of them also otherwise" title={`Of those, files ${fileLabel(m, above.file, true)} brings in otherwise too, not through ${fileLabel(m, below.file, true)}, in some of these units`} kind="other" />
                </>
              );
            })()}
            {direct && (single ? <Fact value={direct.read.size ? "read" : "already read"} label={direct.read.size ? "by the include" : ""} title="Whether the include between them read the file, or it was read before" /> : <Fact value={direct.read.size} label="reading it" title="Units in which the include between them read the file; in the others that was already read" />)}
          </>
        ) : (
          <span className="im-fact">Neither leads to the other{single ? "" : " in any unit"}.</span>
        )}
      </SelectionBar>
    );
  }
  const into = edges.filter((e) => e.to === target).length;
  const kind = { source: "unit", project: "project header", external: "header from outside" }[target.kind];
  return (
    <SelectionBar kind={kind} name={named(target, fileLabel(m, target.file))} mono links={pages([target])} onClose={onClose}>
      {target.kind === "source" ? (
        <>
          <Fact value={dur(target.value)} label="compiling" title="Compiling its unit, without garbage collection and gnumonic's own time" />
          <Fact value={dur(target.preprocess)} label="preprocessing" title="Of it, reading the files: preprocessing and lexing" />
          <Fact value={dur(target.optimization)} label="optimization" title="Of it, the optimization phases: lowering, interprocedural passes, optimizing and generating code" />
        </>
      ) : (
        <>
          <Fact value={dur(target.own)} label="itself" title={"Preprocessing and parsing it, without what it includes (reading it, its functions' bodies and what it declares), and optimizing the functions defined in it" + (single ? "" : ", in all units") + "; partly estimated from samples"} />
          <Fact value={dur(target.value)} label="with includes" title={"The same for it and all it includes" + (single ? "" : ", in all units")} />
          <Fact value={dur(target.preprocess)} label="preprocessing" title="Of it with includes, reading the files: preprocessing and lexing" />
          <Fact value={dur(target.optimization)} label="optimization" title="Of it with includes, optimizing the functions defined in them, but templates' instances; a function inlined into another is optimized as part of that one" />
        </>
      )}
      {!single && <Fact value={target.units.size} label={target.units.size === 1 ? "unit" : "units"} />}
      {target.kind !== "source" && <Fact value={into} label={into === 1 ? "includer" : "includers"} title="Files of the project with an include of it" />}
    </SelectionBar>
  );
}
