// SPDX-License-Identifier: Apache-2.0
//
// Trees of measured time for the flame charts: one unit, or all units merged.
// A node's width is its time; its children lie inside it. What a level does
// not attribute to children is left as a "not attributed" node, so that the
// chart never suggests more is known than was measured.

import { BACKEND, limitNote, rowsOf, type BodyNode, type FnEntry, type FnPasses, type GroupEntry, type Model } from "./model";
import type { Sid } from "./types";
import { PHASE_DESC } from "../components/ui";

export type FlameKind = "root" | "phase" | "part" | "source" | "header" | "group" | "fn" | "pass" | "unit" | "rest" | "omitted" | "gc";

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
  /** What the block is, shown on hover. */
  title?: string;
  /** A few words on what it is, where its name does not say so. */
  gloss?: string;
  /** Its whole name, when the label is shortened. */
  name?: string;
  /** The value is a sum of times that can overlap. */
  summed?: boolean;
  /** How many units the value is of, when it is a sum over them. */
  unitCount?: number;
  /** The value overlaps that of others outside this tree: the bar is hatched. */
  overlaps?: boolean;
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
function withRest(n: FlameNode, what: string, title?: string): FlameNode {
  const covered = n.children.reduce((a, c) => a + c.value, 0);
  if (n.value - covered > 0 && n.children.length > 0) {
    const rest = node(what, "rest", n.value - covered);
    rest.title = title;
    n.children.push(rest);
  }
  return n;
}

const byValue = (a: FlameNode, b: FlameNode) => b.value - a.value;

/** The part of a table by phase and unit in the given phases, in some units (all when null). */
function inPhases(m: Model, table: number[][] | undefined, units: number[] | null, phases: string[]): number {
  if (!table) return 0;
  let ns = 0;
  for (const p of phases) {
    const row = table[m.view.phases.indexOf(p)] ?? [];
    for (const u of units ?? m.units) ns += row[u] ?? 0;
  }
  return ns;
}

/** Blocks for what is no one pass's, function's or header's in the phases: garbage collection and gnumonic. */
function apart(m: Model, units: number[] | null, phases: string[]): FlameNode[] {
  const gc = node("garbage collection", "gc", inPhases(m, m.view.units.gc_phases, units, phases));
  gc.title = "GCC's garbage collection while in this phase; it belongs to no pass, function or header";
  const own = node("gnumonic", "gc", inPhases(m, m.view.units.own_phases, units, phases));
  own.title = "gnumonic's own work while measuring; it is in no other block. What it slows down otherwise is not known";
  return [gc, own].filter((n) => n.value > 0);
}

function withUnits(n: FlameNode, units: Map<number, number> | Set<number> | null | undefined): FlameNode {
  if (units) n.units = new Set(units.keys());
  return n;
}

/** What GCC's lists of passes are, and groups in them, whose names do not say so. */
const PASS_GLOSS: Record<string, string> = {
  all_lowering_passes: "builds the control flow",
  all_small_ipa_passes: "early, per function",
  all_regular_ipa_passes: "whole unit",
  all_late_ipa_passes: "whole unit, late",
  all_passes: "main, per function",
  "*all_optimizations": "on GIMPLE",
  "*all_optimizations_g": "on GIMPLE",
  "*rest_of_compilation": "on RTL",
  "*all-postreload": "after register allocation",
};

/** A block for a node of the pass tree. */
function passBlock(m: Model, n: number): FlameNode {
  const tree = m.view.pass_tree!;
  const name = m.str(tree.name[n]);
  const f = node(name + (tree.occurrence[n] > 1 ? ` #${tree.occurrence[n]}` : ""), "pass", 0, n);
  f.gloss = PASS_GLOSS[name];
  return f;
}

/**
 * A function's passes as blocks, nested as in GCC's pipeline: a pass's block
 * holds its nested passes, its own time as "itself", and what the report
 * left out under it. Values are inclusive, built from these parts.
 */
function passNodes(m: Model, p: FnPasses | undefined, counted = true): FlameNode[] {
  const tree = m.view.pass_tree;
  if (!p || !tree) return [];
  const byNode = new Map<number, FlameNode>();
  const self = new Map<number, number>();
  for (const [n, ns] of p.nodes) {
    byNode.set(n, passBlock(m, n));
    self.set(n, ns);
  }
  const top: FlameNode[] = [];
  const under = (parent: number) => (parent >= 0 ? byNode.get(parent)?.children : undefined) ?? top;
  for (const [n, f] of byNode) under(tree.parent[n]).push(f);
  for (const [parent, count, ns] of p.omitted) {
    const label = counted ? `${count} other pass${count === 1 ? "" : "es"}` : "other passes";
    const o = node(label, "omitted", ns);
    o.title = limitNote(m.view, "function-passes", "passes under each function or pass, the largest first");
    under(parent).push(o);
  }
  // Inclusive values, from the leaves up; a pass's own time beside its nested ones.
  const settle = (f: FlameNode): number => {
    const own = typeof f.ref === "number" && f.kind === "pass" ? self.get(f.ref) ?? 0 : 0;
    const nested = f.children.reduce((a, c) => a + settle(c), 0);
    if (f.children.length > 0 && own > 0) f.children.push(node("itself", "pass", own));
    if (f.kind !== "omitted") f.value = own + nested;
    return f.value;
  };
  top.forEach(settle);
  return top;
}

/** The name of an instance, without what all of its template begin with. */
export function instanceLabel(group: string, name: string): string {
  const shared = group.includes("<") ? group.slice(0, group.indexOf("<")) : "";
  return shared !== "" && name.startsWith(shared) && name.length > shared.length ? "…" + name.slice(shared.length) : name;
}

/**
 * A function under its template: without the part all of the template's
 * instances share, which is its name up to its arguments; in full on hover.
 */
function instanceNode(group: string, name: string, value: number, key: number | undefined, children: FlameNode[] = [], title?: string): FlameNode {
  const label = instanceLabel(group, name);
  const n = node(label, "fn", value, key, children);
  if (label !== name) n.name = name;
  n.title = [label !== name ? name : undefined, title].filter(Boolean).join(" · ") || undefined;
  return n;
}

/** The front end's and the optimization's part of something, as in the tree of all time. */
function frontAndBack(label: string, front: FlameNode, back: FlameNode): FlameNode {
  front.title = "The front end's time in the bodies";
  back.title = "The time of the optimization passes";
  return layout(node(label, "root", front.value + back.value, undefined, [front, back].filter((n) => n.value > 0)));
}

/** Blocks for the units a function's time is in, each one's own. */
function inUnits(m: Model, values: Map<number, number>, children: (u: number) => FlameNode[]): FlameNode[] {
  return [...values].map(([u, ns]) => withRest(node(m.unitName(u), "unit", ns, u, children(u)), "not attributed to passes")).sort(byValue);
}

/** A function's units as a group: the sum of what they took. */
function unitsTogether(n: FlameNode, units: number): FlameNode {
  n.summed = true;
  n.unitCount = units;
  return n;
}

/** The front end's time in a function's body: in the units optimizing it, and the rest. */
function bodyOf(m: Model, f: FnEntry, byUnit: Map<number, number>): { value: number; children: FlameNode[]; units: number } {
  const value = Math.max(f.bodies?.ns ?? 0, f.body);
  const children = inUnits(m, byUnit, () => []);
  if (value > f.body) {
    const n = (f.bodies?.units ?? 0) - byUnit.size;
    const rest = node(n > 0 ? `${plural(n, "unit")} not optimizing it` : "not by unit", "omitted", value - f.body);
    rest.title = "The front end's time in its body in units that did not optimize it (unused, or left to another unit)";
    children.push(rest);
  }
  return { value, children, units: f.bodies?.units ?? byUnit.size };
}

/** The front end's time in the bodies, by function and unit, where it has any. */
function bodiesByUnit(m: Model, rows: Iterable<number>): Map<Sid, Map<number, number>> {
  const F = m.view.functions;
  const byKey = new Map<Sid, Map<number, number>>();
  for (const i of rows) {
    const ns = F.body_ns?.[i] ?? 0;
    if (ns === 0) continue;
    let units = byKey.get(F.key[i]);
    if (!units) byKey.set(F.key[i], (units = new Map()));
    units.set(F.unit[i], (units.get(F.unit[i]) ?? 0) + ns);
  }
  return byKey;
}

/** The time in all_passes below some blocks, where GCC optimizes a function and generates its code after looking at the whole unit. */
export function mainPasses(n: FlameNode): number {
  if (n.kind === "pass" && n.label === "all_passes") return n.value;
  return n.children.reduce((a, c) => a + mainPasses(c), 0);
}

/** The optimization of a function in each unit, with its passes there. */
function optimizedIn(m: Model, f: FnEntry): FlameNode[] {
  return inUnits(m, f.units, (u) => passNodes(m, m.passesOf(u, f.key)));
}

/** The time of a function, in each unit: the front end's in its body, and that of the passes run on it. */
export function functionTree(m: Model, f: FnEntry): FlameNode {
  const F = m.view.functions;
  const rows = [...F.key.keys()].filter((i) => F.key[i] === f.key);
  const body = bodyOf(m, f, bodiesByUnit(m, rows).get(f.key) ?? new Map());
  const front = unitsTogether(node("front end", "phase", body.value, "frontend", body.children), body.units);
  const back = unitsTogether(node("optimization", "phase", f.total, "backend", optimizedIn(m, f)), f.units.size);
  return frontAndBack(m.str(f.name), front, back);
}

/** The time of a template's instances, or of the functions of a name: each one's, in each unit. */
export function groupTree(m: Model, g: GroupEntry): FlameNode {
  const name = m.str(g.group);
  const F = m.view.functions;
  const rows = [...F.group.keys()].filter((i) => F.group[i] === g.group);
  const byUnit = bodiesByUnit(m, rows);
  const fns = g.keys.map((k) => m.fnMap.get(k)!);
  const bodies = fns.map((f) => bodyOf(m, f, byUnit.get(f.key) ?? new Map()));
  const known = bodies.reduce((a, b) => a + b.value, 0);
  const several = g.isTemplate || g.keys.length > 1;
  const front = node("front end", "phase", Math.max(g.bodies?.ns ?? 0, known), "frontend");
  if (known > 0) {
    if (several) {
      front.children = fns
        .map((f, i) => unitsTogether(instanceNode(name, m.str(f.name), bodies[i].value, f.key, bodies[i].children), bodies[i].units))
        .filter((n) => n.value > 0)
        .sort(byValue);
    } else {
      unitsTogether(front, bodies[0].units).children = bodies[0].children;
    }
    if (front.value > known) {
      const rest = node("where not optimized", "omitted", front.value - known);
      rest.title = "Functions of this name that were not optimized, or that share their name, file and line with another";
      front.children.push(rest);
    }
  }
  if (g.bodyUnits) {
    // No unit optimizes it: the front end's time in each unit.
    unitsTogether(front, g.bodyUnits.size).children = inUnits(m, g.bodyUnits, () => []);
    return frontAndBack(name, front, node("optimization", "phase", 0, "backend"));
  }
  const back = node("optimization", "phase", g.total, "backend");
  if (several) back.children = fns.map((f) => unitsTogether(instanceNode(name, m.str(f.name), f.total, f.key, optimizedIn(m, f)), f.units.size)).sort(byValue);
  else unitsTogether(back, fns[0].units.size).children = optimizedIn(m, fns[0]);
  return frontAndBack(name, front, back);
}

/**
 * Optimization time of some rows of functions, by function or template, then
 * by instance, then, in one unit, by pass. Over all units (null) it ends at the
 * functions: each unit's passes are on their pages.
 */
function optimized(m: Model, rows: Iterable<number>, units: number[] | null): FlameNode[] {
  const F = m.view.functions;
  const groups = new Map<number, { total: number; keys: Map<number, number> }>();
  for (const i of rows) {
    let g = groups.get(F.group[i]);
    if (!g) groups.set(F.group[i], (g = { total: 0, keys: new Map() }));
    g.total += F.passes_ns[i];
    g.keys.set(F.key[i], (g.keys.get(F.key[i]) ?? 0) + F.passes_ns[i]);
  }
  const unit = units && units.length === 1 ? units[0] : null;
  const passes = (k: number) => (unit === null ? [] : passNodes(m, m.passesOf(unit, k)));
  const children: FlameNode[] = [];
  for (const [g, e] of groups) {
    const kids =
      e.keys.size > 1 || m.groupMap.get(g)?.isTemplate
        ? [...e.keys]
            .map(([k, ns]) => withUnits(instanceNode(m.str(g), m.str(m.fnMap.get(k)?.name ?? -1), ns, k, passes(k)), units ? null : m.fnMap.get(k)?.units))
            .sort(byValue)
        : passes([...e.keys.keys()][0]);
    children.push(withUnits(node(m.str(g), "group", e.total, g, kids), units ? null : m.groupMap.get(g)?.units));
  }
  return children.sort(byValue);
}

/** Optimization of one unit, or all. */
function optimization(m: Model, value: number, units: number[] | null): FlameNode {
  const rows = units ? units.flatMap((u) => rowsOf(m.fnRows, u)) : m.view.functions.unit.keys();
  const children = optimized(m, rows, units);
  const whole = wholeUnitPasses(m, units && units.length === 1 ? units[0] : null);
  if (whole) children.push(whole);
  children.push(...apart(m, units, BACKEND));
  return withRest(node("optimization and code generation", "phase", value, "backend", children), whole ? "outside any pass" : "not attributed to functions", whole ? "Time in these phases that no pass accounts for" : undefined);
}

/** What the kinds of function bodies are called, and what they are. */
const BODY_KINDS: Record<string, [string, string]> = {
  instance: ["template instances", "Bodies of functions instantiated from templates, with what they need while instantiated, like classes"],
  template: ["template definitions", "Bodies of templates as they are defined: parsed in every unit that includes them, used or not"],
  source: ["other functions outside classes", "Bodies of functions defined outside a class that are neither a template's definition nor an instance of one"],
  other: ["other functions in classes, lambdas", "Bodies of functions defined in a class, of lambdas (also in template instances), and of functions without a definition in the source, like implicit members"],
};

const PLURALS: Record<string, string> = { body: "bodies", "other function or template": "other functions and templates" };
const plural = (n: number, what: string) => `${n} ${n === 1 ? what : PLURALS[what] ?? what + "s"}`;

/** What the limits leave out: what it is, the list, what it keeps; by the level of what is left out. */
const BODY_LISTS: Record<number, [string, string, string]> = {
  2: ["function or template", "body-functions", "functions and templates under each kind of body, the largest first"],
  3: ["function", "body-instances", "functions under each template, the largest first"],
};

/** The front end's time in function bodies: by kind, then function or template, then function. */
function bodies(m: Model, unit: number | null): FlameNode[] {
  return m.bodiesOf(unit).map((b) => bodyNode(m, unit, b));
}

/**
 * The time of the functions defined in a file, summed over units: the front
 * end's in their bodies, and that of the optimization passes run on them.
 */
export function fileTree(m: Model, file: number): FlameNode | null {
  const parts = m.bodiesIn(file).map((b) => bodyNode(m, null, b));
  const sum = (ns: FlameNode[]) => ns.reduce((a, n) => a + n.value, 0);
  const F = m.view.functions;
  const groups = optimized(m, [...F.file.keys()].filter((i) => F.file[i] === file), null);
  const front = node("front end", "phase", sum(parts), "frontend", parts.sort(byValue));
  const back = node("optimization", "phase", sum(groups), "backend", groups);
  return front.value + back.value > 0 ? frontAndBack(m.str(file), front, back) : null;
}

function bodyNode(m: Model, unit: number | null, top: BodyNode): FlameNode {
  const build = (b: BodyNode, parent?: BodyNode): FlameNode => {
    const children = b.children.map((c) => build(c, b));
    const counts = plural(b.bodies, "body") + (unit === null ? ` in ${plural(b.units, "unit")}` : "");
    let n: FlameNode;
    switch (b.level) {
      case 0: {
        const kind = m.view.body_tree?.kinds[b.name] ?? "";
        const [label, title] = BODY_KINDS[kind] ?? [kind, undefined];
        n = node(label, "part", b.ns, undefined, children);
        n.title = title;
        return n;
      }
      case 2:
        n = node(m.str(b.name), "group", b.ns, b.name, children);
        n.title = counts;
        if (unit === null) n.unitCount = b.units;
        return n;
      case 3:
        n = instanceNode(m.str(parent?.name ?? -1), m.str(b.name), b.ns, m.fnByName.get(b.name)?.key, [], counts);
        if (unit === null) n.unitCount = b.units;
        return n;
      default: {
        // The limits keep at least one of what they cut.
        const [what, list, kept] = BODY_LISTS[parent?.children[0]?.level ?? 2];
        n = node(`${plural(b.name, "other " + what)}`, "omitted", b.ns);
        n.title = `${plural(b.bodies, "body")}. ${limitNote(m.view, list, kept)}`;
        return n;
      }
    }
  };
  return build(top);
}

/**
 * The front end: the headers it read, the function bodies, and the rest. Of
 * one unit, with the headers as it read them; over all units (null), only by
 * where they are from.
 */
function frontEnd(m: Model, unit: number | null, value: number): FlameNode {
  const inBodies = bodies(m, unit);
  const front = node("front end", "phase", value, "frontend");
  const pre = node("preprocessing", "part", preprocessing(m, unit), "preprocessing");
  pre.title = "Reading the included files: preprocessing and lexing (in C, also parsing them)";
  pre.children = unit !== null ? includes(m, unit) : origins(m);
  if (pre.value > 0) front.children.push(...(inBodies.length > 0 || unit === null ? [pre] : pre.children));
  front.children.push(...inBodies, ...apart(m, unit === null ? null : [unit], ["frontend"]));
  return inBodies.length > 0
    ? withRest(front, "everything else", "What is left of the front end: declarations, classes, variables, and what comes before and after a function body" + (m.view.units.own_phases ? "" : ", and gnumonic's own work"))
    : withRest(front, "parsing and template instantiation");
}

/** The time of reading the files a unit includes, or all units (null). */
function preprocessing(m: Model, unit: number | null): number {
  const I = m.view.includes;
  const rows = unit === null ? I.unit.keys() : rowsOf(m.includeRows, unit);
  let ns = 0;
  for (const i of rows) if (I.parent[i] < 0) ns += I.preprocess_ns[i];
  return ns;
}

/** The time of reading the project's files and those from outside, each file's own, over all units. */
function origins(m: Model): FlameNode[] {
  const I = m.view.includes;
  const parts = [
    { label: "project headers", title: "Files under the project's directory, without the files they include", ns: 0, units: new Set<number>() },
    { label: "headers from outside", title: "Files outside the project's directory, like the standard library's, without the files they include", ns: 0, units: new Set<number>() },
  ];
  for (const u of m.units) {
    const rows = rowsOf(m.includeRows, u);
    const own = rows.map((i) => I.preprocess_ns[i]);
    rows.forEach((i) => {
      if (I.parent[i] >= 0) own[I.parent[i]] -= I.preprocess_ns[i];
    });
    rows.forEach((i, n) => {
      // Paths are relative to the project's directory when under it.
      const part = parts[m.str(I.file[i]).startsWith("/") ? 1 : 0];
      part.ns += own[n];
      part.units.add(u);
    });
  }
  return parts
    .filter((p) => p.ns > 0)
    .map((p) => {
      const n = node(p.label, "part", p.ns);
      n.title = p.title;
      n.unitCount = p.units.size;
      return n;
    });
}

/** The include tree of a unit, in the order the files were read; the reads of a file by the same one are together. */
function includes(m: Model, unit: number): FlameNode[] {
  const I = m.view.includes;
  const top: FlameNode[] = [];
  const index = new Map<FlameNode | null, Map<number, FlameNode>>();
  const childOf = (parent: FlameNode | null, file: number) => {
    let map = index.get(parent);
    if (!map) index.set(parent, (map = new Map()));
    let c = map.get(file);
    if (!c) {
      c = node(m.str(file), "header", 0, file);
      map.set(file, c);
      (parent?.children ?? top).push(c);
    }
    return c;
  };
  const placed: FlameNode[] = [];
  rowsOf(m.includeRows, unit).forEach((i, n) => {
    const c = childOf(I.parent[i] < 0 ? null : placed[I.parent[i]] ?? null, I.file[i]);
    c.value += I.preprocess_ns[i];
    placed[n] = c;
  });
  return top;
}

/** The phases around the front end and optimization, with the given times. */
function phases(front: FlameNode, back: FlameNode, time: (p: string) => number): FlameNode[] {
  const ph = (p: string) => node(p, "phase", time(p), p);
  const all = [ph("setup"), front, back, ph("output"), ph("finish")];
  for (const n of all) n.title = n.ref === "backend" ? "lowering, interprocedural analysis, optimization and code generation" : PHASE_DESC[String(n.ref)];
  return all.filter((n) => n.value > 0);
}

/** One unit: its phases in the order GCC runs them, headers in the order they were read. */
export function unitTree(m: Model, u: number): FlameNode {
  const time = (p: string) => m.phase(p, u);
  const backend = BACKEND.reduce((a, p) => a + time(p), 0);
  const kids = phases(frontEnd(m, u, time("frontend")), optimization(m, backend, [u]), time);
  return layout(node(m.unitName(u), "root", m.wall(u), undefined, kids));
}

/** All units merged: the same work in several units adds up. */
export function buildTree(m: Model): FlameNode {
  const time = (p: string) => m.phases.find((e) => e.name === p)?.total ?? 0;
  const backend = BACKEND.reduce((a, p) => a + time(p), 0);
  const kids = phases(frontEnd(m, null, time("frontend")), optimization(m, backend, null), time);
  return layout(node("all units", "root", m.view.build.compiler_wall_ns, undefined, kids));
}

/** A total and each unit's part of it, largest first: bars only, laid out by the caller. */
export function unitsTree(m: Model, values: Map<number, number>, label: string, total: number, overlaps = false): FlameNode {
  const runs = [...values].sort((a, b) => b[1] - a[1]).map(([u, ns]) => node(m.unitName(u), "unit", ns, u));
  const root = node(label, "root", total, undefined, runs);
  runs.forEach((r) => (r.parent = root));
  for (const n of [root, ...runs]) n.overlaps = overlaps;
  return root;
}

/** Self times of pass nodes as blocks: a pass's block holds its nested passes and its own time as "itself". */
function passBlocks(m: Model, self: Map<number, number>): FlameNode[] {
  const tree = m.view.pass_tree;
  if (!tree) return [];
  const top: FlameNode[] = [];
  const byNode = new Map<number, FlameNode>();
  const get = (n: number): FlameNode => {
    let f = byNode.get(n);
    if (!f) {
      f = passBlock(m, n);
      byNode.set(n, f);
      (tree.parent[n] >= 0 ? get(tree.parent[n]).children : top).push(f);
    }
    return f;
  };
  for (const n of self.keys()) get(n);
  const settle = (f: FlameNode): number => {
    const own = typeof f.ref === "number" ? self.get(f.ref) ?? 0 : 0;
    const nested = f.children.reduce((a, c) => a + settle(c), 0);
    if (f.children.length > 0 && own > 0) f.children.push(node("itself", "pass", own));
    f.value = own + nested;
    return f.value;
  };
  top.forEach(settle);
  return top;
}

/** The passes of one unit, or all (null), that ran on a unit as a whole; null when there are none, or the report does not have them. */
function wholeUnitPasses(m: Model, unit: number | null): FlameNode | null {
  const self = new Map([...m.passWhole(unit)].filter(([, ns]) => ns > 0));
  const children = passBlocks(m, self).sort(byValue);
  if (children.length === 0) return null;
  const n = node("passes on whole units", "part", children.reduce((a, c) => a + c.value, 0), "whole", children);
  n.title = "Time in passes that work on a unit as a whole, like interprocedural analysis, not on one function";
  return n;
}

/** A pass node with the passes nested in it, in one unit or all (null); null if it has no time. */
export function passSubtree(m: Model, unit: number | null, n: number): FlameNode | null {
  const find = (f: FlameNode): FlameNode | null => {
    if (f.kind === "pass" && f.ref === n) return f;
    for (const c of f.children) {
      const hit = find(c);
      if (hit) return hit;
    }
    return null;
  };
  const sub = passBlocks(m, m.passSelf(unit)).map(find).find((f) => f !== null);
  if (!sub) return null;
  sub.parent = undefined;
  sub.kind = "root";
  return layout(sub);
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

/**
 * The compiler runs of the build by wall time. The runs of a source compiled
 * several times are together, those with the same options too, under the sum
 * of their wall times; options are named by what the runs of the source do not
 * share.
 */
export function runsTree(m: Model): FlameNode {
  const U = m.view.units;
  const run = (u: number) => node(m.unitName(u), "unit", m.wall(u), u);
  const together = (label: string, kind: FlameKind, children: FlameNode[], title: string) => {
    const n = node(label, kind, children.reduce((a, c) => a + c.value, 0), undefined, children.sort(byValue));
    n.summed = true;
    n.title = title;
    return n;
  };
  const rows: FlameNode[] = [];
  for (const source of new Set(U.source)) {
    const all = m.unitsOf(source);
    if (all.length < 2) {
      rows.push(run(all[0]));
      continue;
    }
    const sets = new Map<number, number[]>();
    for (const u of all) {
      const set = U.options?.[u] ?? -1;
      const list = sets.get(set);
      if (list) list.push(u);
      else sets.set(set, [u]);
    }
    const options = [...sets.keys()].map((s) => U.option_sets?.[s] ?? []);
    const named = options.some((of) => of.some((o) => !options.every((x) => x.includes(o))));
    const children =
      sets.size === 1
        ? all.map(run)
        : [...sets.values()].map((list, i) => {
            const own = options[i].filter((o) => !options.every((x) => x.includes(o))).map(m.str);
            const label = own.join(" ") || (named ? "without these options" : "another compiler or order of options");
            return together(`${label} · ${plural(list.length, "run")}`, "part", list.map(run), "Runs with the same compiler and options, named by the options not all runs of the source have; the sum of their wall times");
          });
    const same = sets.size === 1 && U.options ? " with the same options" : "";
    rows.push(together(`${m.str(source)} · ${plural(all.length, "run")}${same}`, "source", children, "A source compiled several times; the sum of the wall times of its runs"));
  }
  rows.sort(byValue);
  return withParents(node("build", "root", m.view.build.wall_ns, undefined, rows));
}

function withParents(n: FlameNode): FlameNode {
  for (const c of n.children) {
    c.parent = n;
    withParents(c);
  }
  return n;
}

/** How many runs compile a source with options it was already compiled with. */
export function repeatedRuns(m: Model): number {
  const U = m.view.units;
  const seen = new Set<string>();
  for (const u of U.options ? m.units : []) seen.add(U.source[u] + ":" + U.options![u]);
  return U.options ? m.nUnits - seen.size : 0;
}
