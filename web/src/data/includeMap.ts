// SPDX-License-Identifier: Apache-2.0
//
// The includes of the project's files as a graph: units' sources, project
// headers by how deep they are included, and the headers from outside where
// the project enters them. Which files lead where is told unit by unit, as
// recorded: two includes that exist in different units make no path.

import { rowsOf, type Model } from "./model";
import type { Sid } from "./types";

export type MapKind = "source" | "project" | "external";

export interface MapNode {
  file: Sid;
  kind: MapKind;
  /** 0 for sources, then by depth; externals last. */
  column: number;
  /** Time: preprocessing of a source's units; what is below a header. */
  value: number;
  /** The part of it that is the file itself, not what it includes; all of it for a source. */
  own: number;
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

export interface IncludeMap {
  nodes: Map<Sid, MapNode>;
  edges: MapEdge[];
  columns: number;
  /** Edges of each unit. */
  byUnit: Map<number, MapEdge[]>;
}

/** Edges and nodes a selection is about, and in how many units each. */
export interface Highlight {
  nodes: Map<Sid, Set<number>>;
  edges: Map<number, Set<number>>;
  /** Units the selection is in. */
  units: Set<number>;
  /** For an include: edges on other paths to the file, in those units; and the units with such. */
  other?: Map<number, Set<number>>;
  otherUnits?: Set<number>;
}

export function buildIncludeMap(m: Model): IncludeMap | null {
  const G = m.view.project_graph;
  if (G.from.length === 0) return null;
  const sources = new Set(m.view.units.source);
  const nodes = new Map<Sid, MapNode>();
  const node = (file: Sid, project: boolean) => {
    let n = nodes.get(file);
    if (!n) {
      const kind: MapKind = sources.has(file) ? "source" : project ? "project" : "external";
      nodes.set(file, (n = { file, kind, column: 0, value: 0, own: 0, units: new Set() }));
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
  // Depth: the longest way from a source, without going around a circle.
  const next = new Map<MapNode, MapNode[]>();
  for (const e of edges) {
    if (e.to.kind !== "project") continue;
    const list = next.get(e.from);
    if (list) list.push(e.to);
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
  for (const n of nodes.values()) if (n.kind === "source" && !state.has(n)) visit(n);
  for (const n of nodes.values()) if (n.kind !== "external" && !state.has(n)) visit(n);
  order.reverse();
  for (const n of order) if (n.kind === "project") n.column = Math.max(n.column, 1);
  for (const n of order) for (const t of next.get(n) ?? []) if (!back.has(n.file + ":" + t.file)) t.column = Math.max(t.column, n.column + 1);
  const deepest = Math.max(0, ...order.map((n) => n.column));
  for (const n of nodes.values()) {
    if (n.kind === "external") n.column = deepest + 1;
    if (n.kind === "source") n.column = 0;
    const header = m.included.get(n.file);
    if (n.kind === "source" || !header) continue;
    n.value = header.total;
    n.own = header.own;
  }
  const I = m.view.includes;
  for (const u of m.units) {
    const n = nodes.get(m.view.units.source[u]);
    if (n) for (const i of rowsOf(m.includeRows, u)) if (I.parent[i] < 0) n.value += I.preprocess_ns[i];
    if (n) n.own = n.value;
  }
  return { nodes, edges, columns: deepest + 2, byUnit };
}

const add = <K>(map: Map<K, Set<number>>, k: K, u: number) => {
  const s = map.get(k);
  if (s) s.add(u);
  else map.set(k, new Set([u]));
};

/** Edges reached from a file along the edges of a unit, in their direction or against it. */
function follow(edges: MapEdge[], start: MapNode, backwards: boolean, without?: MapEdge): Set<MapEdge> {
  const out = new Set<MapEdge>();
  const seen = new Set<MapNode>([start]);
  const todo = [start];
  while (todo.length) {
    const n = todo.pop()!;
    for (const e of edges) {
      if (e === without || (backwards ? e.to : e.from) !== n) continue;
      out.add(e);
      const t = backwards ? e.from : e.to;
      if (!seen.has(t)) {
        seen.add(t);
        todo.push(t);
      }
    }
  }
  return out;
}

/** Everything that leads to a file, and what it leads to, in each unit. */
export function highlightNode(map: IncludeMap, n: MapNode): Highlight {
  const h: Highlight = { nodes: new Map(), edges: new Map(), units: new Set() };
  for (const [u, edges] of map.byUnit) {
    if (!n.units.has(u)) continue;
    h.units.add(u);
    add(h.nodes, n.file, u);
    for (const e of [...follow(edges, n, true), ...follow(edges, n, false)]) {
      add(h.edges, e.id, u);
      add(h.nodes, e.from.file, u);
      add(h.nodes, e.to.file, u);
    }
  }
  return h;
}

/** The paths through an include, and the others to the file it names, in the units it is in. */
export function highlightEdge(map: IncludeMap, edge: MapEdge): Highlight {
  const h: Highlight = { nodes: new Map(), edges: new Map(), units: new Set(), other: new Map(), otherUnits: new Set() };
  for (const u of edge.units) {
    const edges = map.byUnit.get(u) ?? [];
    h.units.add(u);
    add(h.edges, edge.id, u);
    for (const n of [edge.from, edge.to]) add(h.nodes, n.file, u);
    for (const e of [...follow(edges, edge.from, true, edge), ...follow(edges, edge.to, false)]) {
      add(h.edges, e.id, u);
      add(h.nodes, e.from.file, u);
      add(h.nodes, e.to.file, u);
    }
    // Includes that lead to the file without this one, from the source.
    const around = follow(edges, edge.to, true, edge);
    for (const e of around) {
      if (e.from.kind === "source") h.otherUnits!.add(u);
      if (!h.edges.get(e.id)?.has(u)) {
        add(h.other!, e.id, u);
        add(h.nodes, e.from.file, u);
      }
    }
  }
  return h;
}

/** A part of a graph: edges with the units they are in there, and the nodes at their ends. Columns that get empty are left out. */
function part(nodes: Iterable<MapNode>, edges: { edge: MapEdge; units: Set<number> }[], time: (n: MapNode) => { total: number; own: number }): IncludeMap {
  const list = [...nodes];
  const used = [...new Set(list.map((n) => n.column))].sort((a, b) => a - b);
  const copy = new Map<MapNode, MapNode>(
    list.map((n) => {
      const t = time(n);
      return [n, { ...n, column: used.indexOf(n.column), value: t.total, own: t.own, units: new Set<number>() }];
    }),
  );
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
  return { nodes: new Map([...copy.values()].map((n) => [n.file, n])), edges: out, columns: used.length, byUnit };
}

/** The paths that lead to a file and those it leads to; null when it is not in the graph. */
export function mapAround(map: IncludeMap, file: Sid): IncludeMap | null {
  const n = map.nodes.get(file);
  if (!n) return null;
  const h = highlightNode(map, n);
  return part(
    [...map.nodes.values()].filter((x) => h.nodes.has(x.file)),
    map.edges.filter((e) => h.edges.has(e.id)).map((edge) => ({ edge, units: h.edges.get(edge.id)! })),
    (x) => ({ total: x.value, own: x.own }),
  );
}

/** The includes of one unit, with the times in it; null when it has none. */
export function mapOfUnit(m: Model, map: IncludeMap, u: number): IncludeMap | null {
  const edges = map.byUnit.get(u);
  if (!edges) return null;
  const I = m.view.includes;
  let own = 0;
  for (const i of rowsOf(m.includeRows, u)) if (I.parent[i] < 0) own += I.preprocess_ns[i];
  const source = m.view.units.source[u];
  return part(
    new Set(edges.flatMap((e) => [e.from, e.to])),
    edges.map((edge) => ({ edge, units: new Set([u]) })),
    (n) => (n.file === source ? { total: own, own } : m.included.get(n.file)?.byUnit.get(u) ?? { total: 0, own: 0 }),
  );
}
