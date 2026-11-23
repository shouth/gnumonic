// SPDX-License-Identifier: Apache-2.0
//
// Trees of measured time for the flame charts: one unit, or all units merged.
// A node's width is its time; its children lie inside it. What a level does
// not attribute to children is left as a "not attributed" node, so that the
// chart never suggests more is known than was measured.

import { BACKEND, rowsOf, type FnPasses, type Model } from "./model";

export type FlameKind = "root" | "phase" | "header" | "group" | "fn" | "pass" | "unit" | "rest" | "omitted";

export interface FlameNode {
  label: string;
  kind: FlameKind;
  /** Time in ns. */
  value: number;
  /** Phase name, header file Sid, group Sid or function key Sid. */
  ref?: number | string;
  children: FlameNode[];
  /** Units contributing to it (merged trees only). */
  units?: Set<number>;
  /** Filled by layout: offset from the root's start, width, depth. */
  x: number;
  w: number;
  depth: number;
  parent?: FlameNode;
}

function node(label: string, kind: FlameKind, value: number, ref?: number | string, children: FlameNode[] = []): FlameNode {
  return { label, kind, value, ref, children, x: 0, w: 0, depth: 0 };
}

/** Adds a "not attributed" child for the part of a node its children do not cover. */
function withRest(n: FlameNode, what: string): FlameNode {
  const covered = n.children.reduce((a, c) => a + c.value, 0);
  if (n.value - covered > 0 && n.children.length > 0) n.children.push(node(what, "rest", n.value - covered));
  return n;
}

const byValue = (a: FlameNode, b: FlameNode) => b.value - a.value;

function withUnits(n: FlameNode, units: Map<number, number> | Set<number> | null | undefined): FlameNode {
  if (units) n.units = new Set(units.keys());
  return n;
}

/**
 * A function's passes as blocks, nested as in GCC's pipeline: a pass's block
 * holds its nested passes, its own time as "(itself)", and what the report
 * left out under it. Values are inclusive, built from these parts.
 */
function passNodes(m: Model, p: FnPasses | undefined): FlameNode[] {
  const tree = m.view.pass_tree;
  if (!p || !tree) return [];
  const byNode = new Map<number, FlameNode>();
  const self = new Map<number, number>();
  for (const [n, ns] of p.nodes) {
    const occurrence = tree.occurrence[n];
    byNode.set(n, node(m.str(tree.name[n]) + (occurrence > 1 ? ` #${occurrence}` : ""), "pass", 0, n));
    self.set(n, ns);
  }
  const top: FlameNode[] = [];
  const under = (parent: number) => (parent >= 0 ? byNode.get(parent)?.children : undefined) ?? top;
  for (const [n, f] of byNode) under(tree.parent[n]).push(f);
  for (const [parent, count, ns] of p.omitted) {
    under(parent).push(node(`${count} other pass${count === 1 ? "" : "es"} (not in this report)`, "omitted", ns));
  }
  // Inclusive values, from the leaves up; a pass's own time beside its nested ones.
  const settle = (f: FlameNode): number => {
    const own = typeof f.ref === "number" && f.kind === "pass" ? self.get(f.ref) ?? 0 : 0;
    const nested = f.children.reduce((a, c) => a + settle(c), 0);
    if (f.children.length > 0 && own > 0) f.children.push(node("(itself)", "pass", own, f.ref));
    if (f.kind !== "omitted") f.value = own + nested;
    return f.value;
  };
  top.forEach(settle);
  return top;
}

/** Optimization time of one unit (or all), by function or template, then by instance, then by pass. */
function optimization(m: Model, value: number, units: number[] | null): FlameNode {
  const F = m.view.functions;
  const groups = new Map<number, { total: number; keys: Map<number, number> }>();
  const addRow = (i: number) => {
    let g = groups.get(F.group[i]);
    if (!g) groups.set(F.group[i], (g = { total: 0, keys: new Map() }));
    g.total += F.passes_ns[i];
    g.keys.set(F.key[i], (g.keys.get(F.key[i]) ?? 0) + F.passes_ns[i]);
  };
  if (units) for (const u of units) for (const i of rowsOf(m.fnRows, u)) addRow(i);
  else for (let i = 0; i < F.unit.length; i++) addRow(i);
  // A function's passes: in its unit, or summed over all units.
  const scope = units && units.length === 1 ? units[0] : null;
  const passes = (k: number) => passNodes(m, m.passesOf(scope, k));
  const children: FlameNode[] = [];
  for (const [g, e] of groups) {
    const kids =
      e.keys.size > 1 || m.groupMap.get(g)?.isTemplate
        ? [...e.keys]
            .map(([k, ns]) => withUnits(node(m.str(m.fnMap.get(k)?.name ?? -1), "fn", ns, k, passes(k)), units ? null : m.fnMap.get(k)?.units))
            .sort(byValue)
        : passes([...e.keys.keys()][0]);
    children.push(withUnits(node(m.str(g), "group", e.total, g, kids), units ? null : m.groupMap.get(g)?.units));
  }
  children.sort(byValue);
  return withRest(node("optimization and code generation", "phase", value, "backend", children), "not attributed to functions");
}

/** Include trees of the given units, merged by include path. */
function includes(m: Model, units: number[], value: number, timeOrder: boolean): FlameNode {
  const I = m.view.includes;
  const front = node("front end", "phase", value, "frontend");
  const index = new Map<FlameNode, Map<number, FlameNode>>();
  const childOf = (parent: FlameNode, file: number) => {
    let map = index.get(parent);
    if (!map) index.set(parent, (map = new Map()));
    let c = map.get(file);
    if (!c) {
      c = node(m.str(file), "header", 0, file);
      map.set(file, c);
      parent.children.push(c);
    }
    return c;
  };
  for (const u of units) {
    const rows = rowsOf(m.includeRows, u);
    const placed: FlameNode[] = [];
    rows.forEach((i, n) => {
      const parent = I.parent[i] < 0 ? front : placed[I.parent[i]];
      const c = childOf(parent ?? front, I.file[i]);
      c.value += I.preprocess_ns[i];
      if (units.length > 1) (c.units ??= new Set()).add(u);
      placed[n] = c;
    });
  }
  const sortAll = (n: FlameNode) => {
    if (!timeOrder) n.children.sort(byValue);
    n.children.forEach(sortAll);
  };
  sortAll(front);
  return withRest(front, "parsing and template instantiation (not measured per header)");
}

/** The phases around the front end and optimization, with the given times. */
function phases(front: FlameNode, back: FlameNode, time: (p: string) => number): FlameNode[] {
  const ph = (p: string) => node(p, "phase", time(p), p);
  return [ph("setup"), front, back, ph("output"), ph("finish")].filter((n) => n.value > 0);
}

/** One unit: its phases in the order GCC runs them, headers in the order they were read. */
export function unitTree(m: Model, u: number): FlameNode {
  const time = (p: string) => m.phase(p, u);
  const backend = BACKEND.reduce((a, p) => a + time(p), 0);
  const kids = phases(includes(m, [u], time("frontend"), true), optimization(m, backend, [u]), time);
  return layout(node(m.unitName(u), "root", m.wall(u), undefined, kids));
}

/** All units merged: the same work in several units adds up. */
export function buildTree(m: Model): FlameNode {
  const time = (p: string) => m.phases.find((e) => e.name === p)?.total ?? 0;
  const backend = BACKEND.reduce((a, p) => a + time(p), 0);
  const kids = phases(includes(m, m.units, time("frontend"), false), optimization(m, backend, null), time);
  return layout(node("all units", "root", m.view.build.compiler_wall_ns, undefined, kids));
}

/** A total and each unit's part of it, largest first: bars only, laid out by the caller. */
export function unitsTree(m: Model, values: Map<number, number>, label: string, total: number): FlameNode {
  const runs = [...values].sort((a, b) => b[1] - a[1]).map(([u, ns]) => node(m.unitName(u), "unit", ns, u));
  const root = node(label, "root", total, undefined, runs);
  runs.forEach((r) => (r.parent = root));
  return root;
}

/** Places children left to right inside their parent; scales them down if they overflow it. */
function layout(root: FlameNode): FlameNode {
  const visit = (n: FlameNode, x: number, w: number, depth: number) => {
    n.x = x;
    n.w = w;
    n.depth = depth;
    const sum = n.children.reduce((a, c) => a + c.value, 0);
    const k = sum > w && sum > 0 ? w / sum : 1;
    let cx = x;
    for (const c of n.children) {
      c.parent = n;
      visit(c, cx, c.value * k, depth + 1);
      cx += c.value * k;
    }
  };
  visit(root, 0, root.value, 0);
  return root;
}
