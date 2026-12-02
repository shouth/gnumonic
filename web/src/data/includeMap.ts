// SPDX-License-Identifier: Apache-2.0
//
// The includes of the project's files as a graph: units' sources, project
// headers by how deep they are included, and the headers from outside where
// the project enters them. Which files lead where is told unit by unit, as
// recorded: two includes that exist in different units make no path.

import { at, once, type Model } from "./model";
import type { Sid } from "./types";
import { href } from "../route";

export type MapKind = "source" | "project" | "external";

export interface MapNode {
  file: Sid;
  kind: MapKind;
  /** 0 for sources, then by depth; externals last. */
  column: number;
  /**
   * Time: of a source, its units' compiler runs; of a header, the front end's for it and what is below it, and optimizing the
   * functions defined in those; not the instances of templates their lines request.
   */
  value: number;
  /** The part of it that is the file itself, not what it includes; all of it for a source. */
  own: number;
  /** Of those, optimization. */
  back: number;
  backOwn: number;
  units: Set<number>;
}

export interface MapEdge {
  id: number;
  from: MapNode;
  to: MapNode;
  /** Units in which it is, and those in which it read the file. */
  units: Set<number>;
  read: Set<number>;
}

/** What the map tells of its files: their names and pages. */
export interface MapFiles {
  /** The path as shown. */
  str(file: Sid): string;
  /** A file from outside as the project includes it (<vector>), else its path. */
  fileName(file: Sid): string;
  /** The pages of a file: a header's, or those of a source's units. */
  pages(n: MapNode): { label: string; to: string }[];
  /** All files on the map. */
  all(): Sid[];
}

const filesOfModel = new WeakMap<Model, MapFiles>();

/** The map's files as the report's view data tells them. */
export function mapFiles(m: Model): MapFiles {
  let f = filesOfModel.get(m);
  if (!f) {
    const base = (p: string) => p.slice(p.lastIndexOf("/") + 1);
    f = {
      str: m.str,
      fileName: m.fileName,
      pages: (n) => {
        if (n.kind !== "source") return m.headerMap.has(n.file) ? [{ label: "Open page", to: href.header(n.file) }] : [];
        const of = m.unitsOf(n.file);
        return of.map((u) => ({ label: of.length === 1 ? "Open page" : m.str(m.view.units.variant[u]) || base(m.unitName(u)), to: href.unit(u) }));
      },
      all: () => [...new Set([...m.view.project_graph.from, ...m.view.project_graph.to])],
    };
    filesOfModel.set(m, f);
  }
  return f;
}

export interface IncludeMap {
  nodes: Map<Sid, MapNode>;
  edges: MapEdge[];
  columns: number;
  /** Edges of each unit. */
  byUnit: Map<number, MapEdge[]>;
}

/** Edges and nodes a selection is about. */
export interface Highlight {
  nodes: Set<Sid>;
  edges: Set<number>;
  /**
   * Of two files: the other paths to the one below, that do not go through the one above, or from the one above to
   * what the one below leads to that do not go through that; the files only on them; and the units with such. Of the
   * latter, also the files the one below leads to that come in otherwise too.
   */
  other?: Set<number>;
  otherNodes?: Set<Sid>;
  otherUnits?: number;
  alsoOtherwise?: Set<Sid>;
}

export const buildIncludeMap = once((m: Model): IncludeMap | null => {
  const G = m.view.project_graph;
  if (G.from.length === 0) return null;
  const sources = new Set(m.view.units.source);
  const nodes = new Map<Sid, MapNode>();
  const node = (file: Sid, project: boolean) => {
    let n = nodes.get(file);
    if (!n) {
      const kind: MapKind = sources.has(file) ? "source" : project ? "project" : "external";
      nodes.set(file, (n = { file, kind, column: 0, value: 0, own: 0, back: 0, backOwn: 0, units: new Set() }));
    }
    return n;
  };
  const edges: MapEdge[] = G.from.map((f, id) => ({ id, from: node(f, true), to: node(G.to[id], G.to_project[id]), units: new Set(), read: new Set() }));
  const byUnit = new Map<number, MapEdge[]>();
  for (let i = 0; i < G.unit.length; i++) {
    const e = edges[G.edge[i]];
    const u = G.unit[i];
    e.units.add(u);
    if (G.read[i]) e.read.add(u);
    e.from.units.add(u);
    e.to.units.add(u);
    const list = byUnit.get(u);
    if (list) list.push(e);
    else byUnit.set(u, [e]);
  }
  const deepest = layColumns(nodes.values(), edges);
  for (const n of nodes.values()) {
    const header = m.included.get(n.file);
    if (n.kind === "source" || !header) continue;
    Object.assign(n, timeOf(header));
  }
  for (const u of m.units) {
    const n = nodes.get(m.view.units.source[u]);
    if (!n) continue;
    const t = unitTime(m, u);
    n.value += t.value;
    n.back += t.back;
    n.own = n.value;
    n.backOwn = n.back;
  }
  return { nodes, edges, columns: deepest + 2, byUnit };
});

/** Rows of the queries the map is made of (served). */
export interface EdgeRow {
  edge: number;
  from_file: string;
  to_file: string;
  to_project: boolean;
}
export interface EdgeRunRow {
  run: number;
  edge: number;
  read: boolean;
}
export interface MapFileRow {
  file: string;
  name: string;
  spelled: string | null;
  source: boolean;
  value: number;
  own: number;
  back: number;
  back_own: number;
}

/**
 * The map from the database's answers: files are numbered here (their ids are
 * text), and told by `files`, which is returned with it.
 */
export function includeMapOf(edgeRows: EdgeRow[], runRows: EdgeRunRow[], fileRows: MapFileRow[]): { map: IncludeMap; files: MapFiles; ids: string[] } | null {
  if (edgeRows.length === 0) return null;
  const ids: string[] = [];
  const index = new Map<string, Sid>();
  const sid = (id: string) => {
    let n = index.get(id);
    if (n === undefined) {
      n = ids.length;
      ids.push(id);
      index.set(id, n);
    }
    return n;
  };
  const info = new Map(fileRows.map((f) => [sid(f.file), f]));
  const nodes = new Map<Sid, MapNode>();
  const node = (id: string, project: boolean) => {
    const file = sid(id);
    let n = nodes.get(file);
    if (!n) {
      const f = info.get(file);
      const kind: MapKind = f?.source ? "source" : project ? "project" : "external";
      n = { file, kind, column: 0, value: f?.value ?? 0, own: f?.own ?? 0, back: f?.back ?? 0, backOwn: f?.back_own ?? 0, units: new Set() };
      nodes.set(file, n);
    }
    return n;
  };
  const edges: MapEdge[] = edgeRows.map((e) => ({ id: e.edge, from: node(e.from_file, true), to: node(e.to_file, e.to_project), units: new Set(), read: new Set() }));
  const byUnit = new Map<number, MapEdge[]>();
  const byId = new Map(edges.map((e) => [e.id, e]));
  for (const r of runRows) {
    const e = byId.get(r.edge);
    if (!e) continue;
    e.units.add(r.run);
    if (r.read) e.read.add(r.run);
    e.from.units.add(r.run);
    e.to.units.add(r.run);
    const list = byUnit.get(r.run);
    if (list) list.push(e);
    else byUnit.set(r.run, [e]);
  }
  const deepest = layColumns(nodes.values(), edges);
  const files: MapFiles = {
    str: (file) => info.get(file)?.name ?? ids[file],
    fileName: (file) => info.get(file)?.spelled ?? info.get(file)?.name ?? ids[file],
    pages: (n) => (n.kind === "source" ? [] : [{ label: "Open page", to: `#/headers/${ids[n.file]}` }]),
    all: () => [...nodes.keys()],
  };
  return { map: { nodes, edges, columns: deepest + 2, byUnit }, files, ids };
}

/**
 * Puts files in columns by their includes: sources first, then the project's headers by the longest way from a source
 * (without going around a circle), so that every include goes to the right, and headers from outside last. Returns
 * the deepest column of the project's.
 */
function layColumns(nodes: Iterable<MapNode>, edges: MapEdge[]): number {
  const list = [...nodes];
  const next = new Map<MapNode, MapNode[]>();
  for (const e of edges) {
    if (e.to.kind !== "project") continue;
    const to = next.get(e.from);
    if (to) to.push(e.to);
    else next.set(e.from, [e.to]);
  }
  const order: MapNode[] = [];
  const state = new Map<MapNode, 1 | 2>();
  const back = new Set<string>();
  const visit = (n: MapNode) => {
    state.set(n, 1);
    for (const t of next.get(n) ?? []) {
      if (state.get(t) === 1) back.add(n.file + ":" + t.file);
      else if (!state.has(t)) visit(t);
    }
    state.set(n, 2);
    order.push(n);
  };
  for (const n of list) if (n.kind === "source" && !state.has(n)) visit(n);
  for (const n of list) if (n.kind !== "external" && !state.has(n)) visit(n);
  order.reverse();
  for (const n of list) n.column = 0;
  for (const n of order) if (n.kind === "project") n.column = 1;
  for (const n of order) for (const t of next.get(n) ?? []) if (!back.has(n.file + ":" + t.file)) t.column = Math.max(t.column, n.column + 1);
  const deepest = Math.max(0, ...order.map((n) => n.column));
  for (const n of list) {
    if (n.kind === "external") n.column = deepest + 1;
    if (n.kind === "source") n.column = 0;
  }
  return deepest;
}

/** A set of units: which lead where is told for all of them at once. */
type Bits = Uint32Array;

const bitsOf = (units: Iterable<number>, size: number): Bits => {
  const bits = new Uint32Array(Math.ceil(size / 32));
  for (const u of units) bits[u >> 5] |= 1 << (u & 31);
  return bits;
};
const unitsIn = (bits: Bits): Set<number> => {
  const units = new Set<number>();
  bits.forEach((word, i) => {
    for (let b = 0; b < 32; b++) if (word & (1 << b)) units.add(i * 32 + b);
  });
  return units;
};

/** What is looked up to follow includes. */
interface Index {
  units: number;
  from: Map<MapNode, MapEdge[]>;
  to: Map<MapNode, MapEdge[]>;
  /** By edge. */
  bits: Map<MapEdge, Bits>;
}

const indices = new WeakMap<IncludeMap, Index>();

function indexOf(map: IncludeMap): Index {
  let index = indices.get(map);
  if (!index) {
    const units = Math.max(0, ...map.byUnit.keys()) + 1;
    indices.set(map, (index = { units, from: new Map(), to: new Map(), bits: new Map() }));
    for (const e of map.edges) {
      at(index.from, e.from, () => []).push(e);
      at(index.to, e.to, () => []).push(e);
      index.bits.set(e, bitsOf(e.units, units));
    }
  }
  return index;
}

/**
 * The edges reached from a file in some units, along the edges each unit has
 * or against them, with the units they are reached in.
 */
function follow(map: IncludeMap, start: MapNode, units: Bits, backwards: boolean, without?: MapEdge, avoid?: MapNode): Map<MapEdge, Bits> {
  const index = indexOf(map);
  const next = backwards ? index.to : index.from;
  const reached = new Map<MapNode, Bits>([[start, units.slice()]]);
  const edges = new Map<MapEdge, Bits>();
  const todo = new Set([start]);
  for (const n of todo) {
    // It can come up again, in further units.
    todo.delete(n);
    const here = reached.get(n)!;
    for (const e of next.get(n) ?? []) {
      if (e === without) continue;
      const has = index.bits.get(e)!;
      const t = backwards ? e.from : e.to;
      if (t === avoid) continue;
      const there = at(reached, t, () => new Uint32Array(has.length));
      const on = at(edges, e, () => new Uint32Array(has.length));
      let more = false;
      for (let i = 0; i < has.length; i++) {
        const bits = here[i] & has[i];
        on[i] |= bits;
        more ||= (bits & ~there[i]) !== 0;
        there[i] |= bits;
      }
      if (more) todo.add(t);
    }
  }
  for (const [e, bits] of edges) if (bits.every((word) => word === 0)) edges.delete(e);
  return edges;
}

/** The edges that lead to a file, and those it leads to. */
function throughNode(map: IncludeMap, n: MapNode): Map<MapEdge, Bits> {
  const units = bitsOf(n.units, indexOf(map).units);
  const edges = follow(map, n, units, true);
  for (const [e, bits] of follow(map, n, units, false)) {
    const before = edges.get(e);
    edges.set(e, before ? before.map((word, i) => word | bits[i]) : bits);
  }
  return edges;
}

function highlight(nodes: MapNode[], edges: Iterable<MapEdge>): Highlight {
  const h: Highlight = { nodes: new Set(nodes.map((n) => n.file)), edges: new Set() };
  for (const e of edges) {
    h.edges.add(e.id);
    h.nodes.add(e.from.file).add(e.to.file);
  }
  return h;
}

/** Everything that leads to a file, and what it leads to, in each unit. */
export function highlightNode(map: IncludeMap, n: MapNode): Highlight {
  return highlight([n], throughNode(map, n).keys());
}

type Times = Pick<MapNode, "value" | "own" | "back" | "backOwn">;
const NO_TIME: Times = { value: 0, own: 0, back: 0, backOwn: 0 };

/** A header's times, as a node has them: the front end's and optimization. */
function timeOf(t: { own: number; total: number; back: { own: number; total: number } }): Times {
  return { value: t.total + t.back.total, own: t.own + t.back.own, back: t.back.total, backOwn: t.back.own };
}

/** A unit's run, as its source's node has it. */
function unitTime(m: Model, u: number): Times {
  const value = m.unitWork(u);
  const back = m.unitOptimization(u);
  return { value, own: value, back, backOwn: back };
}

/** A part of a graph: edges with the units they are in there, and the nodes at their ends, in columns laid out anew. */
function part(nodes: Iterable<MapNode>, edges: { edge: MapEdge; units: Set<number> }[], time: (n: MapNode) => Times): IncludeMap {
  const list = [...new Set(nodes)];
  const copy = new Map<MapNode, MapNode>(list.map((n) => [n, { ...n, ...time(n), units: new Set<number>() }]));
  const byUnit = new Map<number, MapEdge[]>();
  const out = edges.map(({ edge, units }) => {
    const e: MapEdge = { id: edge.id, from: copy.get(edge.from)!, to: copy.get(edge.to)!, units, read: new Set([...units].filter((u) => edge.read.has(u))) };
    for (const u of units) {
      e.from.units.add(u);
      e.to.units.add(u);
      const of = byUnit.get(u);
      if (of) of.push(e);
      else byUnit.set(u, [e]);
    }
    return e;
  });
  // Columns of its own, by its includes only; without those that get empty.
  layColumns(copy.values(), out);
  const used = [...new Set([...copy.values()].map((n) => n.column))].sort((a, b) => a - b);
  for (const n of copy.values()) n.column = used.indexOf(n.column);
  return { nodes: new Map([...copy.values()].map((n) => [n.file, n])), edges: out, columns: used.length, byUnit };
}

/** The paths that lead to a file and those it leads to; null when it is not in the graph. */
export function mapAround(map: IncludeMap, file: Sid): IncludeMap | null {
  const n = map.nodes.get(file);
  if (!n) return null;
  const edges = throughNode(map, n);
  return part(
    [n, ...[...edges.keys()].flatMap((e) => [e.from, e.to])],
    map.edges.flatMap((edge) => {
      const bits = edges.get(edge);
      return bits ? [{ edge, units: unitsIn(bits) }] : [];
    }),
    (x) => x,
  );
}

/** The includes of one unit, with the times in it; null when it has none. */
export function mapOfUnit(m: Model, map: IncludeMap, u: number): IncludeMap | null {
  const edges = map.byUnit.get(u);
  if (!edges) return null;
  const source = m.view.units.source[u];
  return part(
    new Set(edges.flatMap((e) => [e.from, e.to])),
    edges.map((edge) => ({ edge, units: new Set([u]) })),
    (n) => {
      if (n.file === source) return unitTime(m, u);
      const t = m.included.get(n.file)?.byUnit.get(u);
      return t ? timeOf(t) : NO_TIME;
    },
  );
}

/**
 * The files of each column, from top to bottom: heaviest first, then moved
 * towards what they are connected to (each to the mean place of the files at
 * the other ends of its includes, weighed by the units that have them), to
 * cross fewer lines: column by column from the left with what is to the left
 * of each, then from the right, again and again, keeping the order that
 * crosses least.
 */
export function arrange(map: IncludeMap, rounds = 12): MapNode[][] {
  const columns: MapNode[][] = Array.from({ length: map.columns }, () => []);
  for (const n of map.nodes.values()) columns[n.column].push(n);
  for (const list of columns) list.sort((a, b) => b.value - a.value);
  const rows = Math.max(...columns.map((l) => l.length));
  const y = new Map<MapNode, number>();
  const put = (list: MapNode[]) => list.forEach((n, i) => y.set(n, (rows - list.length) / 2 + i));
  columns.forEach(put);
  const near = new Map<MapNode, [MapNode, number][]>();
  for (const e of map.edges) {
    at(near, e.from, () => []).push([e.to, e.units.size]);
    at(near, e.to, () => []).push([e.from, e.units.size]);
  }
  const sweep = (c: number, side: (o: MapNode) => boolean) => {
    const list = columns[c];
    const place = new Map<MapNode, number>();
    for (const n of list) {
      let [sum, weight] = [0, 0];
      for (const [o, units] of near.get(n) ?? []) {
        if (!side(o)) continue;
        sum += y.get(o)! * units;
        weight += units;
      }
      place.set(n, weight ? sum / weight : y.get(n)!);
    }
    // Stable: those at the same place keep their order.
    list.sort((a, b) => place.get(a)! - place.get(b)!);
    put(list);
  };
  let best = columns.map((l) => [...l]);
  let least = crossings(map, y);
  for (let r = 0; r < rounds; r++) {
    for (let c = 1; c < columns.length; c++) sweep(c, (o) => o.column < c);
    for (let c = columns.length - 2; c >= 0; c--) sweep(c, (o) => o.column > c);
    const now = crossings(map, y);
    if (now < least) [least, best] = [now, columns.map((l) => [...l])];
  }
  return best;
}

/**
 * About how many pairs of includes cross, their lines taken as straight:
 * of two that span the same columns, those whose ends are in the other
 * order; counted by the columns they span, which is quick.
 */
export function crossings(map: IncludeMap, y: Map<MapNode, number>): number {
  const spans = new Map<string, [number, number, number][]>();
  for (const e of map.edges) at(spans, `${e.from.column}:${e.to.column}`, () => []).push([y.get(e.from)!, y.get(e.to)!, e.units.size]);
  let count = 0;
  for (const list of spans.values()) {
    // Inversions of the ends' order, by the starts' order: merge sort would
    // do, but spans are small.
    list.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    for (let i = 0; i < list.length; i++) for (let j = i + 1; j < list.length; j++) if (list[i][0] < list[j][0] && list[i][1] > list[j][1]) count++;
  }
  return count;
}

/** Two files selected together: the one above (that leads to the other), and the one below. */
export interface MapPair {
  above: MapNode;
  below: MapNode;
}

/**
 * The paths from one file (`from`) to what another below it (`not`) leads to that do not go through that one, in
 * units.
 */
function toWhat(map: IncludeMap, from: MapNode, not: MapNode, units: Bits): Map<MapEdge, Bits> {
  const down = follow(map, from, units, false, undefined, not);
  // What the other leads to, in which units: the ends of the paths through it below it.
  const below = new Map<MapNode, Bits>();
  const up = new Map<MapEdge, Bits>();
  const beyond = follow(map, not, units, false);
  for (const [e, bits] of beyond) {
    const was = below.get(e.to);
    below.set(e.to, was ? was.map((word, i) => word | bits[i]) : bits.slice());
  }
  for (const [n, bits] of below) {
    for (const [e, b] of follow(map, n, bits, true, undefined, not)) {
      const was = up.get(e);
      up.set(e, was ? was.map((word, i) => word | b[i]) : b.slice());
    }
  }
  const out = new Map<MapEdge, Bits>();
  for (const [e, bits] of down) {
    const there = up.get(e);
    if (!there) continue;
    const both = bits.map((word, i) => word & there[i]);
    if (both.some((word) => word !== 0)) out.set(e, both);
  }
  return out;
}

/**
 * How one file comes into units through another, in the units where one leads down to the other: the paths from the
 * one above to the one below (an include between them is such a path), and the units with such. With the file a page
 * is of (`page`), what of its map that tells, as the page's map has all paths through that file. When it is the one
 * below: also how the one above comes in from the units' sources, and the other paths from those to it that do not go
 * through the one above. When it is the one above: also what the one below leads to, and the other paths from it to
 * that which do not go through the one below. Null when neither leads to the other.
 */
export function pairOf(map: IncludeMap, a: MapNode, b: MapNode, page?: MapNode): (MapPair & { light: Highlight; units: number }) | null {
  const units = bitsOf([...a.units].filter((u) => b.units.has(u)), indexOf(map).units);
  for (const [above, below] of [[a, b], [b, a]]) {
    const down = follow(map, above, units, false);
    const up = follow(map, below, units, true);
    const on = new Map<MapEdge, Bits>();
    const reached = new Uint32Array(units.length);
    for (const [e, bits] of down) {
      const there = up.get(e);
      if (!there) continue;
      const both = bits.map((word, i) => word & there[i]);
      if (both.every((word) => word === 0)) continue;
      on.set(e, both);
      if (e.to === below) both.forEach((word, i) => (reached[i] |= word));
    }
    if (on.size === 0) continue;
    const add = (edges: Map<MapEdge, Bits>) => {
      for (const [e, bits] of edges) {
        const was = on.get(e);
        on.set(e, was ? was.map((word, i) => word | bits[i]) : bits);
      }
    };
    // Upwards from the one above, or downwards from the one below: away from the page's file.
    const upwards = page !== above;
    add(upwards ? follow(map, above, reached, true) : follow(map, below, reached, false));
    const light = highlight([above, below], on.keys());
    if (page === below || page === above) {
      light.other = new Set();
      light.otherNodes = new Set();
      const otherUnits = new Uint32Array(units.length);
      // The files the other paths lead to (from the page's file).
      const ends = new Set<Sid>();
      // To the page's file without the one above, or from it without the one below to what that leads to.
      const others = page === below ? follow(map, below, reached, true, undefined, above) : toWhat(map, above, below, reached);
      for (const [e, bits] of others) {
        if (e.from.kind === "source") bits.forEach((word, i) => (otherUnits[i] |= word));
        const path = on.get(e);
        if (!path || bits.some((word, i) => (word & ~path[i]) !== 0)) {
          light.other.add(e.id);
          const end = page === below ? e.from : e.to;
          if (!light.nodes.has(end.file)) light.otherNodes.add(end.file);
          ends.add(e.to.file);
        }
      }
      for (const f of light.otherNodes) light.nodes.add(f);
      if (page === below) light.otherUnits = unitsIn(otherUnits).size;
      else light.alsoOtherwise = new Set([...ends].filter((f) => light.nodes.has(f) && !light.otherNodes!.has(f)));
    }
    return { above, below, light, units: unitsIn(reached).size };
  }
  return null;
}
