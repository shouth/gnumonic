// SPDX-License-Identifier: Apache-2.0
//
// The includes of the project's files as a graph: units' sources, project
// headers by how deep they are included, and the headers from outside where
// the project enters them. Which files lead where is told unit by unit, as
// recorded: two includes that exist in different units make no path. The
// server lays the files out (cli/src/db/includes.rs); here what a selection
// is about is followed.

import { baked, type MapAnswer } from "../db/api";

/** A file, by its number in a map. */
export type Sid = number;

/** The value of a key, made first where there is none. */
function at<K, V>(map: Map<K, V>, key: K, make: () => V): V {
  let v = map.get(key);
  if (v === undefined) map.set(key, (v = make()));
  return v;
}

export type MapKind = "source" | "project" | "external";

export interface MapNode {
  file: Sid;
  kind: MapKind;
  /** 0 for sources, then by depth; externals last. */
  column: number;
  /** Its place in its column, from the top. */
  row: number;
  /**
   * Time: of a source, compiling its units; of a header, preprocessing and parsing it and what is below it, and optimizing the
   * functions defined in those; not the instances of templates their lines request.
   */
  value: number;
  /** The part of it that is the file itself, not what it includes; all of it for a source. */
  own: number;
  /** Of those, optimization. */
  optimization: number;
  optimizationOwn: number;
  /** Of those, preprocessing: reading the files. */
  preprocess: number;
  preprocessOwn: number;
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

/** The units of an include, as the server tells them: base64 of 32-bit words, little endian. */
function unitsOf(text: string): Set<number> {
  const bytes = Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
  const words = new DataView(bytes.buffer);
  const units = new Set<number>();
  for (let w = 0; w * 4 < bytes.length; w++) {
    const word = words.getUint32(w * 4, true);
    if (word === 0) continue;
    for (let b = 0; b < 32; b++) if (word & (1 << b)) units.add(w * 32 + b);
  }
  return units;
}

/**
 * The map from the server's answer: files are numbered here (their ids are text), and told by `files`, which is
 * returned with it. Null where there are no includes.
 */
export function includeMapOf(a: MapAnswer): { map: IncludeMap; files: MapFiles; ids: string[] } | null {
  if (a.edges.length === 0) return null;
  const ids = a.files.map((f) => f.file);
  const nodes = new Map<Sid, MapNode>(
    a.files.map((f, i) => [i, { file: i, kind: f.kind, column: f.column, row: f.row, value: f.value, own: f.own, optimization: f.optimization, optimizationOwn: f.optimization_own, preprocess: f.preprocess, preprocessOwn: f.preprocess_own, units: new Set<number>() }]),
  );
  const byUnit = new Map<number, MapEdge[]>();
  const edges: MapEdge[] = a.edges.map((r) => {
    const e: MapEdge = { id: r.id, from: nodes.get(r.from)!, to: nodes.get(r.to)!, units: unitsOf(r.units), read: unitsOf(r.read) };
    for (const u of e.units) {
      e.from.units.add(u);
      e.to.units.add(u);
      at(byUnit, u, () => []).push(e);
    }
    return e;
  });
  const files: MapFiles = {
    str: (file) => a.files[file]?.name ?? ids[file],
    fileName: (file) => a.files[file]?.spelled ?? a.files[file]?.name ?? ids[file],
    // A report in one file has no page of a header.
    pages: (n) => (n.kind === "source" || baked() ? [] : [{ label: "Open page", to: `#/headers/${ids[n.file]}` }]),
    all: () => [...nodes.keys()],
  };
  return { map: { nodes, edges, columns: a.columns, byUnit }, files, ids };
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
