// SPDX-License-Identifier: Apache-2.0
//
// Trees of measured time for the flame charts: one unit, or all units merged.
// A node's width is its time; its children lie inside it. What a level does
// not attribute to children is left as a "not attributed" node, so that the
// chart never suggests more is known than was measured.

import { at, limitNote, once, rowsOf, timeOfFn, type BodyNode, type FnEntry, type FnPasses, type GroupEntry, type Model, type PerUnit, type TemplateEntry } from "./model";
import type { RequestRows, Sid, TemplateDetails, UnitFrontEnd } from "./types";
import { plural } from "../format";
import { href } from "../route";

export type FlameKind = "root" | "phase" | "part" | "list" | "source" | "header" | "group" | "fn" | "pass" | "whole" | "unit" | "request" | "place" | "rest" | "omitted" | "gc";

export interface FlameNode {
  label: string;
  kind: FlameKind;
  /** Time in ns. */
  value: number;
  /** Phase name, header file Sid, group Sid or function key Sid. */
  ref?: number | string;
  /** Where it links to, where `ref` does not tell (a line of a file's source). */
  link?: string;
  children: FlameNode[];
  /** What the block is, shown on hover. */
  title?: string;
  /** A few words on what it is, where its name does not say so. */
  gloss?: string;
  /** The gloss is code, like a line of the source: it gets room of its own. */
  glossIsCode?: boolean;
  /** Its whole name, when the label is shortened. */
  name?: string;
  /** The value is a sum of times that can overlap. */
  summed?: boolean;
  /** An estimate, of so many samples. */
  samples?: number;
  /** How many units the value is of, when it is a sum over them or of merged trees. */
  unitCount?: number;
  /** What it is one of, for the list of its kind: "functions", "lines"... */
  listOf?: string;
  /** Its children are in an order of their own, like the phases; else they are shown by time. */
  inOrder?: boolean;
  /** The parts its bar is drawn in, from the left (a run's phases), adding up to its value. */
  parts?: PhasePart[];
  /** The value overlaps that of others outside this tree: the bar is hatched. */
  overlaps?: boolean;
  /** Its children, asked for when it is opened: until then it has none. */
  load?: () => Promise<FlameNode[]>;
  /** Filled by layout: offset from the root's start, width, depth. */
  x: number;
  w: number;
  depth: number;
  parent?: FlameNode;
}

/** A part of a run's wall time: the front end, optimization and code generation, or the other phases. */
export interface PhasePart {
  value: number;
  tone: "front" | "back" | "other";
}

/** A unit's wall time by phase, in the order GCC runs them: the front end, optimization, and the rest. */
export function phaseParts(m: Model, u: number): PhasePart[] {
  const P = m.view.phases;
  let front = 0;
  let back = 0;
  P.forEach((p, i) => {
    if (p.optimization) back += m.phase(i, u);
    else if (p.name === "frontend") front += m.phase(i, u);
  });
  return [
    { value: front, tone: "front" },
    { value: back, tone: "back" },
    { value: Math.max(0, m.wall(u) - front - back), tone: "other" },
  ];
}

export function node(label: string, kind: FlameKind, value: number, ref?: number | string, children: FlameNode[] = []): FlameNode {
  return { label, kind, value, ref, children, x: 0, w: 0, depth: 0 };
}

/** Adds a "not attributed" child for the part of a node its children do not cover. */
export function withRest(n: FlameNode, what: string, title?: string): FlameNode {
  const covered = n.children.reduce((a, c) => a + c.value, 0);
  if (n.value - covered > 0 && n.children.length > 0) {
    const rest = node(what, "rest", n.value - covered);
    rest.title = title;
    n.children.push(rest);
  }
  return n;
}

const byValue = (a: FlameNode, b: FlameNode) => b.value - a.value;

const frontEndPhase = (m: Model) => m.view.phases.findIndex((p) => p.name === "frontend");
const optimizationPhases = (m: Model) => [...m.view.phases.keys()].filter((p) => m.view.phases[p].optimization);

/** The part of a table by phase and unit in the given phases, in a unit or all (null). */
function inPhases(m: Model, table: number[][], unit: number | null, phases: number[]): number {
  let ns = 0;
  for (const p of phases) {
    for (const u of unit === null ? m.units : [unit]) ns += table[p][u];
  }
  return ns;
}

/** Blocks for what is no one pass's, function's or header's in the phases: garbage collection and gnumonic. */
function apart(m: Model, unit: number | null, phases: number[]): FlameNode[] {
  const gc = node("garbage collection", "gc", inPhases(m, m.view.units.gc_phases, unit, phases));
  gc.title = "GCC's garbage collection while in this phase; it belongs to no pass, function or header";
  const own = node("gnumonic", "gc", inPhases(m, m.view.units.own_phases, unit, phases));
  own.title =
    "gnumonic's work in its callbacks while measuring; it is in no other block. Measuring slows GCC down more than this, " +
    "a tenth or so of a compile in all (GCC's timers it turns on, sampling, GCC calling it after every pass), which is in the other blocks";
  return [gc, own].filter((n) => n.value > 0);
}

/** What GCC's lists of passes are, and groups in them, whose names do not say so. */
export const PASS_GLOSS: Record<string, string> = {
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
  const f = node(m.passName(n), "pass", 0, n);
  f.gloss = PASS_GLOSS[m.str(m.view.pass_tree.name[n])];
  return f;
}

/**
 * A function's passes as blocks, nested as in GCC's pipeline: a pass's block
 * holds its nested passes, its own time as "itself", and what the report
 * left out under it. Values are inclusive, built from these parts.
 */
function passNodes(m: Model, p: FnPasses | undefined, total: number): FlameNode[] {
  const tree = m.view.pass_tree;
  if (!p) {
    if (total === 0) return [];
    const o = node("passes not in this report", "omitted", total);
    o.title = limitNote(m.view, "unit-functions", "functions of each unit with their passes, the largest first");
    return [o];
  }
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
    const o = node(plural(count, "other pass"), "omitted", ns);
    o.title = limitNote(m.view, "function-passes", "passes under each function or pass, the largest first");
    under(parent).push(o);
  }
  // Inclusive values, from the leaves up; a pass's own time beside its nested ones.
  const settle = (f: FlameNode): number => {
    const own = typeof f.ref === "number" && f.kind === "pass" ? self.get(f.ref) ?? 0 : 0;
    const nested = f.children.reduce((a, c) => a + settle(c), 0);
    if (f.children.length > 0 && own > 0) {
      // As "itself" is elsewhere: last, with what no part tells of.
      const itself = node("itself", "rest", own);
      itself.title = "The pass's own time, without the passes in it";
      f.children.push(itself);
    }
    if (f.kind !== "omitted") f.value = own + nested;
    return f.value;
  };
  top.forEach(settle);
  return top;
}

/** The name of an instance, without what all of its template begin with. */
export function instanceLabel(group: string, name: string): string {
  // Only where its arguments are all there is to tell it apart by: an earlier
  // list of arguments would be cut in two.
  const first = group.indexOf("<");
  const shared = first >= 0 && group.indexOf("<...>") === first && first + 5 === group.length ? group.slice(0, first) : "";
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
  const root = node(label, "root", front.value + back.value, undefined, [front, back].filter((n) => n.value > 0));
  root.inOrder = true;
  return layout(root);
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
    const ns = F.body_ns[i];
    if (ns === 0) continue;
    let units = byKey.get(F.key[i]);
    if (!units) byKey.set(F.key[i], (units = new Map()));
    units.set(F.unit[i], (units.get(F.unit[i]) ?? 0) + ns);
  }
  return byKey;
}

/** The time of a function, in each unit: the front end's in its body, and that of the passes run on it. */
export function functionTree(m: Model, f: FnEntry): FlameNode {
  const F = m.view.functions;
  const rows = [...F.key.keys()].filter((i) => F.key[i] === f.key);
  const body = bodyOf(m, f, bodiesByUnit(m, rows).get(f.key) ?? new Map());
  const its = unitsTogether(node("its body", "part", body.value), body.units);
  its.title = "Parsing its body (or instantiating it)";
  const front = unitsTogether(node("front end", "phase", body.value, "frontend", [its]), body.units);
  const back = unitsTogether(node("optimization", "phase", f.total, "backend", passesOver(m, f)), f.units.size);
  withRest(back, "not attributed to passes");
  return frontAndBack(m.str(f.name), front, back);
}

/**
 * What a line requests over all units, the front end's time (blue) and optimization's (orange) of each instance
 * together: the instances it requests first, and what they request in turn, each with all below it.
 */
export function lineTree(m: Model, label: string, front: RequestRows, back: RequestRows): FlameNode {
  return chainTree(m, label, "place", front, back);
}

/**
 * What a function requests, over all units, the front end's time (blue) and optimization's (orange) together: the
 * instances it requests first, and what they request in turn; not its own time.
 */
export function functionRequestsTree(m: Model, f: FnEntry, front: RequestRows, back: RequestRows): FlameNode {
  const root = chainTree(m, m.str(f.name), "fn", front, back);
  // Its own time is not of it: its body, of an instance what is not below it.
  root.children = root.children.filter((c) => !(c.kind === "part" && c.label === "its body"));
  const sum = (tone: string) => root.children.reduce((a, c) => a + (c.parts?.find((q) => q.tone === tone)?.value ?? 0), 0);
  root.value = root.children.reduce((a, c) => a + c.value, 0);
  root.parts = [{ value: sum("front"), tone: "front" }, { value: sum("back"), tone: "back" }];
  root.samples = undefined;
  return layout(root);
}

/**
 * What a template's instances request, over all units, the front end's time (blue) and optimization's (orange)
 * together: from its outermost instances in each unit, and what that requests in turn; not its own time.
 */
export function templateRequestsTree(m: Model, name: Sid, front: RequestRows, back: RequestRows): FlameNode {
  return chainTree(m, m.str(name), "group", front, back);
}

/** What `lineTree`, `functionRequestsTree` and `templateRequestsTree` are: a tree of the front end and one of optimization, of the same shape, as one. */
function chainTree(m: Model, label: string, kind: FlameKind, front: RequestRows, back: RequestRows): FlameNode {
  interface Acc { id: string; what: number; name: Sid; key: number; front: number; back: number; estimated: number; samples: number; units: number; children: Map<string, Acc> }
  const make = (id: string, what: number, name: Sid, key: number): Acc => ({ id, what, name, key, front: 0, back: 0, estimated: 0, samples: 0, units: 0, children: new Map() });
  const top = make("", 0, -1, -1);
  for (const [t, isBack] of [[front, false], [back, true]] as const) {
    const at: Acc[] = [];
    t.parent.forEach((p, i) => {
      let a = top;
      if (i > 0) {
        const what = t.what[i];
        const id = what === 2 ? "other" : what === 13 ? "body" : t.key[i] >= 0 ? `k${t.key[i]}` : `n${t.name[i]}`;
        const up = at[p];
        a = up.children.get(id) ?? make(id, what, t.name[i], t.key[i]);
        up.children.set(id, a);
        // Of what is left out, the count of the larger.
        if (what === 2) a.name = Math.max(a.name, t.name[i]);
      }
      if (isBack) a.back += t.ns[i];
      else {
        a.front += t.ns[i];
        a.estimated += t.estimated_ns[i];
        a.samples += t.samples[i];
      }
      a.units = Math.max(a.units, t.units[i]);
      at.push(a);
    });
  }
  const parted = (n: FlameNode, f: number, b: number) => {
    n.parts = [{ value: f, tone: "front" }, { value: b, tone: "back" }];
    return n;
  };
  const build = (a: Acc, root: boolean): FlameNode => {
    const value = a.front + a.back;
    let n: FlameNode;
    if (root) n = node(label, kind, value);
    else if (a.what === 13) {
      n = node("its body", "part", value);
      n.title = "Parsing its body (blue) and optimizing it (orange), without the functions in it (lambdas) and what its lines request";
    } else if (a.what === 2) {
      n = node(plural(a.name, "other"), "omitted", value);
      n.title = "Each small, or more than this report keeps; " + limitNote(m.view, "front-end", "under each, the largest first");
    } else {
      n = node(m.str(a.name), "request", value, a.key >= 0 ? a.key : undefined);
      n.title = "Its front end's time and optimization, with all it requests in turn";
    }
    parted(n, a.front, a.back);
    if (a.estimated * 2 > value) n.samples = a.samples;
    if (a.units > 0) n.unitCount = a.units;
    const kids = [...a.children.values()].map((c) => build(c, false)).sort(byValue);
    // Its own part is what its children leave: not a block of its own, so that the chains stand out.
    n.children = kids;
    return n;
  };
  const root = build(top, true);
  root.inOrder = false;
  return layout(root);
}


/** The same by unit: its body in each, and its optimization in each with the passes there. */
export function functionTreeByUnit(m: Model, f: FnEntry): FlameNode {
  const F = m.view.functions;
  const rows = [...F.key.keys()].filter((i) => F.key[i] === f.key);
  const body = bodyOf(m, f, bodiesByUnit(m, rows).get(f.key) ?? new Map());
  const its = unitsTogether(node("its body", "part", body.value, undefined, body.children), body.units);
  its.title = "Parsing its body (or instantiating it), by unit";
  const front = unitsTogether(node("front end", "phase", body.value, "frontend", [its]), body.units);
  listedOf(front);
  const inEach = inUnits(m, f.units, (u) => passNodes(m, m.passesOf(u, f.key), f.units.get(u) ?? 0));
  const back = unitsTogether(node("optimization", "phase", f.total, "backend", inEach), f.units.size);
  return frontAndBack(m.str(f.name), front, back);
}

/** The passes run on a function, summed over the units optimizing it. */
function passesOver(m: Model, f: FnEntry): FlameNode[] {
  const self = new Map<number, number>();
  const omitted = new Map<number, [number, number]>();
  let unknown = 0;
  for (const [u, ns] of f.units) {
    const p = m.passesOf(u, f.key);
    if (!p) {
      unknown += ns;
      continue;
    }
    for (const [n, own] of p.nodes) self.set(n, (self.get(n) ?? 0) + own);
    // Different passes can be left out in different units: as many as in the unit with most.
    for (const [parent, count, own] of p.omitted) {
      const [c, all] = omitted.get(parent) ?? [0, 0];
      omitted.set(parent, [Math.max(c, count), all + own]);
    }
  }
  const nodes = passNodes(m, { nodes: [...self], omitted: [...omitted].map(([parent, [count, ns]]) => [parent, count, ns]) }, 0);
  if (unknown > 0) nodes.push(...passNodes(m, undefined, unknown));
  return nodes.sort(byValue);
}

/**
 * Optimization time of some rows of functions, by function or template, then
 * by instance, then, in one unit, by pass. Over all units (null) it ends at the
 * functions: each unit's passes are on their pages.
 */
function optimized(m: Model, rows: Iterable<number>, unit: number | null): FlameNode[] {
  const F = m.view.functions;
  const groups = new Map<number, { total: number; keys: Map<number, number> }>();
  for (const i of rows) {
    let g = groups.get(F.group[i]);
    if (!g) groups.set(F.group[i], (g = { total: 0, keys: new Map() }));
    g.total += F.passes_ns[i];
    g.keys.set(F.key[i], (g.keys.get(F.key[i]) ?? 0) + F.passes_ns[i]);
  }
  const passes = (k: number, ns: number) => (unit === null ? [] : passNodes(m, m.passesOf(unit, k), ns));
  const of = (n: FlameNode, units: PerUnit) => {
    if (unit === null) n.unitCount = units.size;
    return n;
  };
  const instance = (g: GroupEntry, k: number, ns: number) => {
    const f = m.fnMap.get(k)!;
    return of(instanceNode(m.str(g.group), m.str(f.name), ns, k, passes(k, ns)), f.units);
  };
  const children = [...groups].map(([id, e]) => {
    const g = m.groupMap.get(id)!;
    const kids = e.keys.size > 1 || g.isTemplate ? [...e.keys].map(([k, ns]) => instance(g, k, ns)).sort(byValue) : passes(...[...e.keys][0]);
    const n = of(node(m.str(id), "group", e.total, id, kids), g.units);
    n.listOf = "functions";
    return n;
  });
  return children.sort(byValue);
}

/**
 * Optimization of one unit, or all (null): as the front end, by the files and
 * functions whose bodies it has, each function where its body is; in a unit
 * whose front end is not told by files (C), by function.
 */
function optimization(m: Model, value: number, unit: number | null): FlameNode {
  const f = m.frontEndOf(unit);
  const children = f ? filesOf(m, f, unit, true) : optimized(m, rowsOf(m.fnRows, unit!), unit);
  const whole = wholeUnitPasses(m, unit);
  if (whole) children.push(whole);
  children.push(...apart(m, unit, optimizationPhases(m)));
  const n = withRest(node("optimization and code generation", "phase", value, "backend", children), "outside any pass", "Time in these phases that no pass accounts for");
  listedOf(n);
  return n;
}

/** What the kinds of function bodies are called, and what they are. */
const BODY_KINDS: Record<string, [string, string]> = {
  instance: ["template instances", "Bodies of functions instantiated from templates, with what they need while instantiated, like classes"],
  template: ["template definitions", "Bodies of templates as they are defined: parsed in every unit that includes them, used or not"],
  source: ["other functions outside classes", "Bodies of functions defined outside a class that are neither a template's definition nor an instance of one"],
  other: ["other functions in classes, lambdas", "Bodies of functions defined in a class, of lambdas (also in template instances), and of functions without a definition in the source, like implicit members"],
};

/** What the limits leave out: what it is, the list, what it keeps; by the level of what is left out. */
const BODY_LISTS: Record<number, [string, string, string]> = {
  2: ["function or template", "body-functions", "functions and templates under each kind of body, the largest first"],
  3: ["function", "body-instances", "functions under each template, the largest first"],
};

/**
 * The time of the functions defined in a file, summed over units: the front
 * end's in their bodies, and that of the optimization passes run on them.
 */
export function fileTree(m: Model, file: number): FlameNode | null {
  // As in a unit's front end, but reading it; optimization where the front end has the functions' bodies.
  const tree = m.frontEndOfFile(file);
  const front = node("front end", "phase", tree?.tree.ns[0] ?? 0, "frontend", tree ? filesOf(m, tree, null) : []);
  front.title = "What is done for it but reading it: what it declares, its functions' bodies, and what their lines request";
  listedOf(front);
  const back = node("optimization", "phase", tree?.back.ns[0] ?? 0, "backend", tree ? filesOf(m, tree, null, true) : []);
  listedOf(back);
  back.title = "Optimizing the functions whose bodies the front end has here: those defined in it, and the instances its lines request first";
  return front.value + back.value > 0 ? frontAndBack(m.str(file), front, back) : null;
}

function bodyNode(m: Model, unit: number | null, top: BodyNode): FlameNode {
  const build = (b: BodyNode, parent?: BodyNode): FlameNode => {
    const children = b.children.map((c) => build(c, b));
    const counts = plural(b.bodies, "body") + (unit === null ? ` in ${plural(b.units, "unit")}` : "");
    let n: FlameNode;
    switch (b.level) {
      case 0: {
        const kind = m.view.body_tree.kinds[b.name];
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
        n = node(plural(b.name, "other " + what), "omitted", b.ns);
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
  const front = node("front end", "phase", value, "frontend");
  const pre = node("preprocessing", "part", m.preprocessing(unit), "preprocessing");
  pre.title = "Reading the included files: preprocessing and lexing (in C, also parsing them)";
  pre.children = unit !== null ? includes(m, unit) : origins(m);
  if (pre.value > 0) front.children.push(pre);
  const byFile = m.frontEndOf(unit);
  if (!byFile) {
    // Not by files (in C, what is read is parsed as it is): the functions'
    // bodies, as kinds of bodies tell nothing more there.
    const items = m.bodiesOf(unit).flatMap((b) => bodyNode(m, unit, b).children);
    const omitted = items.filter((n) => n.kind === "omitted");
    const functions = items.filter((n) => n.kind !== "omitted");
    functions.forEach((n) => (n.listOf = "functions"));
    if (omitted.length > 0) {
      const count = omitted.reduce((a, n) => a + (Number(/^\d+/.exec(n.label)?.[0]) || 0), 0);
      const rest = node(plural(count, "other"), "omitted", omitted.reduce((a, n) => a + n.value, 0));
      rest.title = omitted[0].title;
      functions.push(rest);
    }
    front.children.push(...functions, ...apart(m, unit, [frontEndPhase(m)]));
    listedOf(front);
  } else {
    // The rest by the files it is for.
    const files = filesOf(m, byFile, unit);
    front.children.push(...files, ...apart(m, unit, [frontEndPhase(m)]));
    // What rounding the samples' parts loses goes to the largest file of the project.
    const left = front.value - front.children.reduce((a, c) => a + c.value, 0);
    const largest = files.filter((c) => c.kind === "header").reduce((a: FlameNode | undefined, c) => (!a || c.value > a.value ? c : a), undefined);
    if (largest && Math.abs(left) * 1000 < front.value) largest.value += left;
    listedOf(front);
    return withRest(front, "not attributed", "What is not told apart");
  }
  return withRest(front, "everything else", "What is left of the front end: declarations, classes, variables, and what comes before and after a function body");
}

/**
 * A unit's front end by the files it is for. What is mostly estimated from
 * samples is marked so; the rest is measured. Or, `back`, optimizing the
 * functions, each where the front end has its body.
 */
function filesOf(m: Model, f: UnitFrontEnd, unit: number | null, back = false): FlameNode[] {
  const t = back ? f.back : f.tree;
  // A function's or an instance's: optimization's color, not the front end's.
  const fn = back ? "fn" : "request";
  const nodes: FlameNode[] = [];
  // The file each row is of.
  const fileAt: (Sid | undefined)[] = [];
  t.parent.forEach((parent, i) => {
    fileAt.push(t.what[i] === 4 ? t.name[i] : parent >= 0 ? fileAt[parent] : undefined);
    const what = t.what[i];
    const value = t.ns[i];
    let n: FlameNode;
    if (i === 0) n = node("", "part", value);
    else if (what === 4 && m.str(t.name[i]) === "?") {
      n = node("no place in the source", "part", value);
      n.title = "Where GCC tells no place: what it does at the end of the unit, say";
    } else if (what === 4) {
      n = node(m.fileName(t.name[i]), "header", value, m.headerMap.has(t.name[i]) ? t.name[i] : undefined);
      n.name = m.str(t.name[i]);
      n.title = back
        ? "Optimizing the functions whose bodies the front end has here: those defined in it, and the instances its lines request first"
        : "What is done for this file, but reading it: its functions' bodies, what it declares, and what its lines request";
    } else if (what === 13 && back) {
      n = node("itself", "part", value);
      n.title = "Optimizing the function itself, without the functions in it (lambdas) and the instances its lines request";
      const key = t.key[t.parent[i]];
      if (unit !== null && key >= 0) n.children = passNodes(m, m.passesOf(unit, key), value);
    } else if (what === 13) {
      n = node("its body", "part", value);
      n.title = "Parsing the function's body, without the bodies of functions in it (lambdas) and what its lines request";
    } else if (what === 5) {
      n = node("declarations", "part", value);
      n.title = "Parsing what the file declares and defines, outside of function bodies";
    } else if (what === 2) {
      n = node(plural(t.name[i], "other"), "omitted", value);
      n.title = "Each less than 1% of the front end and not among the largest few of a large part, or more than this report keeps; " + limitNote(m.view, "front-end", "under each, the largest first");
    } else if (what === 12) {
      n = node("files from outside", "list", value);
      n.title = back
        ? "Files from outside of the project, like the standard library's: optimizing the functions whose bodies the front end has there. Listed by time; those that are small or many are counted together"
        : "Files from outside of the project, like the standard library's: what is done for them but reading them. Listed by time; those that are small or many are counted together";
    } else if (what === 11 && t.name[i] < 0) {
      n = node("outside of functions", "part", value);
      n.title = "In no function's body: what lines in class definitions, default arguments or at namespace scope request, and functions with no lines known (like implicit members)";
    } else if (what === 11) {
      n = node(m.str(t.name[i]), fn, value, t.key[i] >= 0 ? t.key[i] : undefined);
      n.gloss = `line ${t.line[i]}`;
      n.title = back
        ? "Optimizing it, the functions in it (lambdas), and the instances its lines request first"
        : "Its body, the functions in it (lambdas), and what its lines request: instances of templates, and what they need";
    } else if (what === 6) {
      n = node(`line ${t.line[i]}`, "place", value);
      if (t.text[i] >= 0) n.gloss = m.str(t.text[i]);
      n.glossIsCode = true;
      const what = back ? "Optimizing what this line requests first" : "What this line requests";
      n.title = t.text[i] >= 0 ? what : `${what} (the file changed since the build, or cannot be read)`;
      const row = fileAt[i] === undefined ? undefined : m.sourceRow(fileAt[i]!);
      if (row !== undefined) n.link = href.source(row, unit, t.line[i]);
    } else if (what === 10) {
      n = node("not divided", "rest", value);
      n.title = "What is left of the front end without preprocessing and function bodies; no samples tell what it is";
    } else {
      n = node(m.str(t.name[i]), fn, value, t.key[i] >= 0 ? t.key[i] : undefined);
      if (back && what === 9) n.title = "Optimizing a function whose lines are not known";
    }
    // An estimate when most of it is.
    if (t.estimated_ns[i] * 2 > value) n.samples = t.samples[i];
    // Of a list, as of the files of the project, its units are not told.
    if (t.units[i] >= 0 && what !== 12) n.unitCount = t.units[i];
    n.listOf = ({ 0: "instances", 4: "files of the project", 6: "lines", 9: "functions", 11: "functions" } as Record<number, string>)[what];
    if (what === 11 && t.name[i] < 0) n.listOf = undefined;
    nodes.push(n);
    if (i > 0) nodes[parent].children.push(n);
  });
  for (const n of nodes) {
    if (n.kind !== fn && n.kind !== "place") continue;
    const covered = n.children.reduce((a, c) => a + (c.samples ?? 0), 0);
    const before = n.children.length;
    // Optimizing a function itself, in a unit: by pass.
    const key = typeof n.ref === "number" && n.kind === "fn" && unit !== null ? n.ref : undefined;
    if (back && key !== undefined && before === 0) {
      n.children = passNodes(m, m.passesOf(unit!, key), n.value);
      continue;
    }
    withRest(n, "itself", back ? "Optimizing it, without the instances it requests" : "Without what it requests");
    if (back && key !== undefined && n.children.length > before) {
      const itself = n.children[before];
      itself.kind = "part";
      itself.children = passNodes(m, m.passesOf(unit!, key), itself.value);
    }
    if (n.children.length > before && n.samples !== undefined) n.children[before].samples = n.samples - covered;
  }
  nodes.slice(1).forEach(listedOf);
  return nodes[0].children;
}

/**
 * Where kinds of work and items (files, functions, lines...) are children of a node together, the items into a list of
 * their own: the kinds of work are told whatever their time, the items by time.
 */
export function listedOf(n: FlameNode) {
  const apart = (c: FlameNode) => c.kind === "part" || c.kind === "list" || c.kind === "whole" || c.kind === "rest" || c.kind === "gc";
  const items = n.children.filter((c) => !apart(c));
  if (!n.children.some((c) => c.kind === "part" || c.kind === "whole") || !items.some((c) => c.kind !== "omitted")) return;
  const kinds = [...new Set(items.flatMap((c) => (c.listOf ? [c.listOf] : [])))];
  const list = node(kinds.join(" and ") || "the rest", "list", items.reduce((a, c) => a + c.value, 0), undefined, items);
  list.title = "Listed by time; those that are small or many are counted together";
  const samples = items.map((c) => c.samples);
  if (samples.every((s) => s !== undefined)) list.samples = samples.reduce((a, s) => a + s!, 0);
  // Before other lists, like the files from outside.
  n.children = [...n.children.filter((c) => apart(c) && c.kind !== "list"), list, ...n.children.filter((c) => c.kind === "list")];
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
      const part = parts[I.project[i] ? 0 : 1];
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

/** The phases in the order GCC runs them, those that passes run in as one. */
function phases(m: Model, unit: number | null): FlameNode[] {
  const out: FlameNode[] = [];
  let backend = 0;
  m.view.phases.forEach((p, i) => {
    const ns = m.phase(i, unit);
    if (p.optimization) backend += ns;
    const last = p.optimization && !m.view.phases[i + 1]?.optimization;
    if (last) {
      const n = optimization(m, backend, unit);
      n.title = "lowering, interprocedural analysis, optimization and code generation";
      out.push(n);
    } else if (!p.optimization) {
      const n = p.name === "frontend" ? frontEnd(m, unit, ns) : node(p.name, "phase", ns, p.name);
      n.title = p.description;
      out.push(n);
    }
  });
  return out.filter((n) => n.value > 0);
}

function inPhaseOrder(label: string, value: number, kids: FlameNode[]): FlameNode {
  const root = node(label, "root", value, undefined, kids);
  root.inOrder = true;
  return layout(root);
}

/** One unit: its phases in the order GCC runs them, headers in the order they were read. */
export function unitTree(m: Model, u: number): FlameNode {
  return inPhaseOrder(m.unitName(u), m.wall(u), phases(m, u));
}

/** All units merged: the same work in several units adds up. */
export const buildTree = once((m: Model): FlameNode => inPhaseOrder("all units", m.view.build.compiler_wall_ns, phases(m, null)));

/** A total and each unit's part of it, largest first: bars only, laid out by the caller. */
/** A unit's part of a time, and the part of it estimated from samples. */
interface UnitTime {
  unit: number;
  ns: number;
  estimated: number;
  samples: number;
}

/** Units by their part of a total, the largest first, and what is not told by unit. */
function unitTimesTree(m: Model, times: Iterable<UnitTime>, total: number, samples?: number): FlameNode {
  const runs = [...times].sort((a, b) => b.ns - a.ns || a.unit - b.unit).map((t) => {
    const n = node(m.unitName(t.unit), "unit", t.ns, t.unit);
    if (t.estimated * 2 > t.ns || (t.ns === 0 && t.samples === 0 && samples !== undefined)) n.samples = t.samples;
    return n;
  });
  const covered = runs.reduce((a, r) => a + r.value, 0);
  // Units' estimates add up to about the whole's: no more than rounding is not a part.
  const rest = total - covered > total / 1000;
  const root = node("all units", "root", rest ? total : covered, undefined, runs);
  root.samples = samples;
  if (rest) {
    const rest = node("not by unit", "omitted", total - covered);
    rest.title = "The front end's time in its body in units that did not optimize it (unused, or left to another unit)";
    runs.push(rest);
  }
  runs.forEach((r) => (r.parent = root));
  return root;
}

/** A function's time in each unit: the front end's for it and that of the passes run on it. */
/** A function's time in each unit: its body, where a unit optimizes it, and its optimization; the rest of its bodies by no unit. */
export function functionUnits(m: Model, f: FnEntry): FlameNode {
  const by = new Map<number, UnitTime>();
  const at = (unit: number) => by.get(unit) ?? by.set(unit, { unit, ns: 0, estimated: 0, samples: 0 }).get(unit)!;
  const F = m.view.functions;
  const rows = [...F.key.keys()].filter((i) => F.key[i] === f.key);
  for (const [u, ns] of bodiesByUnit(m, rows).get(f.key) ?? []) at(u).ns += ns;
  for (const [u, ns] of f.units) at(u).ns += ns;
  return unitTimesTree(m, by.values(), timeOfFn(f));
}

/** A template's time with what it requests in each unit, estimated. */
export function templateUnits(m: Model, t: TemplateEntry, details: TemplateDetails): FlameNode {
  const U = details.units;
  const times = U.unit.map((unit, i) => ({ unit, ns: U.ns[i], estimated: U.estimated_ns[i], samples: U.samples[i] }));
  return unitTimesTree(m, times, t.front, t.samples);
}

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
    if (f.children.length > 0 && own > 0) {
      // As "itself" is elsewhere: last, with what no part tells of.
      const itself = node("itself", "rest", own);
      itself.title = "The pass's own time, without the passes in it";
      f.children.push(itself);
    }
    f.value = own + nested;
    return f.value;
  };
  top.forEach(settle);
  return top;
}

/** The passes of one unit, or all (null), that ran on a unit as a whole; null when there are none. */
function wholeUnitPasses(m: Model, unit: number | null): FlameNode | null {
  const self = new Map([...m.passWhole(unit)].filter(([, ns]) => ns > 0));
  const children = passBlocks(m, self).sort(byValue);
  if (children.length === 0) return null;
  const n = node("passes on whole units", "whole", children.reduce((a, c) => a + c.value, 0), undefined, children);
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

/**
 * The functions with the most time in a pass (including its nested passes),
 * under the pass's total: what the report left out, and what no function
 * accounts for (IPA passes, say), last.
 */
export function passFunctionsTree(m: Model, unit: number | null, n: number, total: number): FlameNode {
  const data = m.passFunctionsOf(unit, n);
  const children = (data?.rows ?? []).map(([key, ns]) => node(m.str(m.fnMap.get(key)!.name), "fn", ns, key));
  if (data?.omitted) {
    const o = node(plural(data.omitted.count, "other function"), "omitted", data.omitted.ns);
    o.title = limitNote(m.view, "pass-functions", "functions under each pass, the largest first");
    children.push(o);
  }
  const listed = children.reduce((a, c) => a + c.value, 0);
  if (total > listed) children.push(node("not attributed to any function", "rest", total - listed));
  const root = node(m.passName(n), "pass", total, undefined, children);
  return withParents(root);
}

/**
 * A template's instances and what they request (down), or what requests it as
 * far as places in the source (up): the front end's time.
 */
export function requestTree(m: Model, details: TemplateDetails, way: "up" | "down", name: string): FlameNode {
  const rows = details[way];
  const list = way === "down" ? "template-instances" : "template-requests";
  const nodes: FlameNode[] = [];
  rows.parent.forEach((parent, i) => {
    const what = rows.what[i];
    const label = i === 0 ? name : what === 2 ? plural(rows.name[i], "other") : what === 3 ? "matching" : m.str(rows.name[i]);
    const first = way === "down" && parent === 0 && i > 0 && what === 0;
    const n = first ? instanceNode(name, label, rows.ns[i], undefined) : node(label, "request", rows.ns[i]);
    n.kind = i === 0 ? "root" : what === 1 ? "place" : what === 2 ? "omitted" : what === 3 ? "part" : "request";
    n.ref = what !== 1 && rows.key[i] >= 0 ? rows.key[i] : undefined;
    // A place: the line in its source, of a file of the project.
    const at = what === 1 ? m.sourceAt(label) : undefined;
    if (at) n.link = href.source(at.row, null, at.line);
    n.unitCount = i === 0 || rows.units[i] < 0 ? undefined : rows.units[i];
    n.samples = rows.samples[i];
    if (what === 1) {
      n.title = rows.text[i] >= 0 ? "Where in the source it starts, and what is written there" : "Where in the source it starts (what is written there is not known: the file changed since the build, or cannot be read)";
      if (rows.text[i] >= 0) n.gloss = m.str(rows.text[i]);
      n.glossIsCode = true;
    }
    n.listOf = what === 1 ? "places" : "instances";
    if (what === 2) n.title = "Each less than 1% of the whole and not among the largest few of a large part, or more than this report keeps; " + limitNote(m.view, parent === 0 ? list : "template-requests", "of these, the largest first");
    if (what === 3) n.title = "Matching its arguments without processing an instance: overload resolution, partial specializations, aliases";
    nodes.push(n);
    if (i > 0) nodes[parent].children.push(n);
  });
  if (way === "down") {
    for (const n of nodes.slice(1)) {
      const covered = n.children.reduce((a, c) => a + (c.samples ?? 0), 0);
      const before = n.children.length;
      withRest(n, "itself", "Without what it requests");
      if (n.children.length > before) n.children[before].samples = (n.samples ?? 0) - covered;
    }
  }
  nodes.forEach(listedOf);
  return layout(nodes[0]);
}

/** Places children left to right inside their parent; scales them down if they overflow it. */
export function layout(root: FlameNode): FlameNode {
  const visit = (n: FlameNode, x: number, w: number, depth: number) => {
    n.x = x;
    n.w = w;
    n.depth = n.kind === "list" ? depth - 1 : depth;
    const sum = n.children.reduce((a, c) => a + c.value, 0);
    const k = sum > w && sum > 0 ? w / sum : 1;
    let cx = x;
    for (const c of n.children) {
      c.parent = n;
      // A list is no block of the chart: its items are where it would be.
      visit(c, cx, c.value * k, n.kind === "list" ? depth : depth + 1);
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
  const run = (u: number) => {
    const n = node(m.unitName(u), "unit", m.wall(u), u);
    n.parts = phaseParts(m, u);
    return n;
  };
  const together = (label: string, kind: FlameKind, children: FlameNode[], title: string) => {
    const n = node(label, kind, children.reduce((a, c) => a + c.value, 0), undefined, children.sort(byValue));
    n.parts = (["front", "back", "other"] as const).map((tone, i) => ({ tone, value: children.reduce((a, c) => a + (c.parts?.[i].value ?? 0), 0) }));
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
      at(sets, U.options[u], () => []).push(u);
    }
    const options = [...sets.keys()].map((s) => U.option_sets[s]);
    const named = options.some((of) => of.some((o) => !options.every((x) => x.includes(o))));
    const children =
      sets.size === 1
        ? all.map(run)
        : [...sets.values()].map((list, i) => {
            const own = options[i].filter((o) => !options.every((x) => x.includes(o))).map(m.str);
            const label = own.join(" ") || (named ? "without these options" : "another compiler or order of options");
            return together(`${label} · ${plural(list.length, "run")}`, "group", list.map(run), "Runs with the same compiler and options, named by the options not all runs of the source have; the sum of their wall times");
          });
    const same = sets.size === 1 ? " with the same options" : "";
    rows.push(together(`${m.str(source)} · ${plural(all.length, "run")}${same}`, "source", children, "A source compiled several times; the sum of the wall times of its runs"));
  }
  rows.sort(byValue);
  return withParents(node("build", "root", m.view.build.wall_ns, undefined, rows));
}

export function withParents(n: FlameNode): FlameNode {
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
  for (const u of m.units) seen.add(U.source[u] + ":" + U.options[u]);
  return m.nUnits - seen.size;
}
