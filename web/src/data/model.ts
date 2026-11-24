// SPDX-License-Identifier: Apache-2.0
//
// Groups and sums the view's rows by the keys the CLI computed. Every total is
// defined as in the text reports (cli/src/summary.rs, functions.rs, headers.rs);
// nothing here depends on GCC's details.

import type { BodyRows, Sid, View } from "./types";

export const BACKEND = ["lowering", "ipa", "late_ipa", "optimize_codegen"];

/** Time per unit (unit index → ns). */
export type PerUnit = Map<number, number>;

export interface FnEntry {
  key: Sid;
  name: Sid;
  group: Sid;
  isTemplate: boolean;
  file: Sid;
  line: number;
  total: number;
  units: PerUnit;
  /** The part of its optimization in GCC's list all_passes. */
  main: number;
  /** The front end's time in its body, in the units optimizing it. */
  body: number;
  /** The same over all units, and in how many; undefined when not known. */
  bodies: { ns: number; units: number } | undefined;
  /** Declared inline, also by being defined in a class or constexpr. */
  inline: boolean;
}

export interface GroupEntry {
  group: Sid;
  isTemplate: boolean;
  file: Sid;
  total: number;
  /** The time of those of its functions that several units process. */
  inSeveral: number;
  units: PerUnit;
  keys: Sid[];
  /** The front end's time in the bodies of its instances, all of them. */
  frontEnd: number;
  /** The units with a body of it or optimizing it. */
  allUnits: number;
  /** The front end's time in each unit, of one that no unit optimizes. */
  bodyUnits: Map<number, number> | undefined;
}

export interface TimevarEntry {
  name: Sid;
  wall: number;
  units: number;
}

export interface HeaderEntry {
  file: Sid;
  /** The units reading it. */
  units: Set<number>;
  fromProject: boolean;
  bytes: number | undefined;
}

/** What is below a header, along all #include directives (see IncludeReach). */
export interface BelowEntry {
  own: number;
  total: number;
  count: number;
  units: number;
}

export interface PhaseEntry {
  id: number;
  name: string;
  total: number;
}

/** A node of the front end's time in function bodies (see BodyTrees). */
export interface BodyNode {
  level: number;
  name: number;
  ns: number;
  bodies: number;
  units: number;
  children: BodyNode[];
}

/** The passes of a function as the report has them. */
export interface FnPasses {
  /** [pass tree node, self ns]. */
  nodes: [number, number][];
  /** What the report's limit left out: [parent node or -1, count, inclusive ns]. */
  omitted: [number, number, number][];
}

/** The functions with the most time in a pass, and what the report left out. */
export interface PassFunctions {
  rows: [Sid, number][];
  omitted?: { count: number; ns: number };
}

/** Row range [start, end) of a column set, per unit. */
type Ranges = Int32Array;

export interface Model {
  view: View;
  nUnits: number;
  str(i: Sid): string;
  unitName(u: number): string;
  /** A pass of the tree, told apart from those of the same name beside it. */
  passName(node: number): string;
  wall(u: number): number;
  phase(name: string, u: number): number;
  /** Units in record order. */
  units: number[];
  /** The units of a source. */
  unitsOf(source: Sid): number[];
  fns: FnEntry[];
  fnMap: Map<Sid, FnEntry>;
  groups: GroupEntry[];
  groupMap: Map<Sid, GroupEntry>;
  timevars: TimevarEntry[];
  headers: HeaderEntry[];
  /** What is below a file. */
  below(file: Sid): BelowEntry;
  /** The time preprocessing a file itself and all below it, in each unit whose includes lead to it. */
  belowByUnit(file: Sid): Map<number, { own: number; total: number }>;
  headerMap: Map<Sid, HeaderEntry>;
  phases: PhaseEntry[];
  fnRows: Ranges;
  includeRows: Ranges;
  timevarRows: Ranges;
  /** A function's passes in a unit; undefined when it has none there. */
  passesOf(unit: number, key: Sid): FnPasses | undefined;
  /** Self time of each pass node in a unit, or summed over all units (null). */
  passSelf(unit: number | null): Map<number, number>;
  /** The same for the part on units as a whole, not on a function. */
  passWhole(unit: number | null): Map<number, number>;
  /** A pass node's time including its nested passes, in each unit. */
  passByUnit(node: number): PerUnit;
  /** How many times each pass node ran, over all units. */
  passRuns(): Map<number, number>;
  /** The front end's time in function bodies by kind, in a unit or over all units (null). */
  bodiesOf(unit: number | null): BodyNode[];
  /** The same over all units for the functions defined in a file. */
  bodiesIn(file: Sid): BodyNode[];
  /** A function by its printed name, when no other has that (names have no parameters). */
  fnByName: Map<Sid, FnEntry>;
  passFunctionsOf(unit: number | null, node: number): PassFunctions | undefined;
}

/** Why a row is "not in this report": the list's limit, and how to keep everything. */
export function limitNote(view: View, list: string, what: string): string {
  const limit = view.limits.find(([name]) => name === list)?.[1];
  const kept = limit === null || limit === undefined ? "" : `This report keeps ${limit} ${what}; `;
  return `${kept}gnumonic report --html --limit ${list}=all keeps them all (--limit all: every list).`;
}

function add(m: Map<number, number>, k: number, ns: number) {
  m.set(k, (m.get(k) ?? 0) + ns);
}

/** The entry of a key, made when it is not there. */
export function at<K, V>(m: Map<K, V>, k: K, make: () => V): V {
  let v = m.get(k);
  if (v === undefined) m.set(k, (v = make()));
  return v;
}

/** What is only made when something is asked of it. */
function lazy<T>(make: () => T): () => T {
  let made: { value: T } | null = null;
  return () => (made ??= { value: make() }).value;
}

/** Rows are emitted unit by unit; find each unit's range. */
function ranges(unitCol: number[], nUnits: number): Ranges {
  const r = new Int32Array(nUnits * 2).fill(-1);
  for (let i = 0; i < unitCol.length; i++) {
    const u = unitCol[i];
    if (r[u * 2] < 0) r[u * 2] = i;
    r[u * 2 + 1] = i + 1;
  }
  return r;
}

export function rowsOf(r: Ranges, u: number): number[] {
  const s = r[u * 2];
  if (s < 0) return [];
  const out: number[] = [];
  for (let i = s; i < r[u * 2 + 1]; i++) out.push(i);
  return out;
}

/** A column of unit_passes by pass node, in a unit or summed over all (null). */
function perPassNode(view: View, column: number[]) {
  const t = view.unit_passes;
  const byUnit = new Map<number, Map<number, number>>();
  t.node.forEach((n, i) => {
    for (const u of [t.unit[i], -1]) add(at(byUnit, u, () => new Map()), n, column[i]);
  });
  return (unit: number | null): Map<number, number> => byUnit.get(unit ?? -1) ?? new Map();
}

/** The nodes of body trees; `top` gets the top ones, with their row. */
function bodyNodes(t: BodyRows, top: (n: BodyNode, row: number) => void) {
  const nodes: BodyNode[] = [];
  for (let i = 0; i < t.unit.length; i++) {
    const n: BodyNode = { level: t.level[i], name: t.name[i], ns: t.ns[i], bodies: t.bodies[i], units: t.units[i], children: [] };
    nodes.push(n);
    if (t.parent[i] >= 0) nodes[t.parent[i]].children.push(n);
    else top(n, i);
  }
}

/** Index of pass times by unit, then key. */
function indexFunctionPasses(view: View) {
  const index = new Map<number, Map<Sid, FnPasses>>();
  const entry = (u: number, k: Sid) => at(at(index, u, () => new Map()), k, (): FnPasses => ({ nodes: [], omitted: [] }));
  const t = view.function_passes;
  for (let i = 0; i < t.key.length; i++) entry(t.unit[i], t.key[i]).nodes.push([t.node[i], t.self_ns[i]]);
  const o = t.omitted;
  for (let i = 0; i < o.key.length; i++) entry(o.unit[i], o.key[i]).omitted.push([o.parent[i], o.count[i], o.inclusive_ns[i]]);
  return index;
}

/** The front end's and optimization time of a function or template. */
export const timeOf = (g: GroupEntry) => g.total + g.frontEnd;

function onlyByName(fns: Iterable<FnEntry>): Map<Sid, FnEntry> {
  const byName = new Map<Sid, FnEntry | null>();
  for (const f of fns) byName.set(f.name, byName.has(f.name) ? null : f);
  return new Map([...byName].filter((e): e is [Sid, FnEntry] => e[1] !== null));
}

export function buildModel(view: View): Model {
  const S = view.strings;
  const U = view.units;
  const nUnits = U.source.length;
  const str = (i: Sid) => (i < 0 ? "" : S[i]);
  const unitName = (u: number) => {
    const v = U.variant[u];
    return str(U.source[u]) + (v >= 0 ? " [" + str(v) + "]" : "");
  };
  const passName = (n: number) => str(view.pass_tree.name[n]) + (view.pass_tree.occurrence[n] > 1 ? ` #${view.pass_tree.occurrence[n]}` : "");
  const wall = (u: number) => U.end_ns[u] - U.start_ns[u];
  const phaseIndex = new Map(view.phases.map((p, i) => [p, i]));
  const phase = (name: string, u: number) => {
    const i = phaseIndex.get(name);
    return i === undefined ? 0 : U.phases[i][u];
  };

  // Functions and templates, and the functions optimized.
  const GB = view.group_bodies;
  const groupMap = new Map<Sid, GroupEntry>();
  GB.group.forEach((group, i) => {
    groupMap.set(group, {
      group, isTemplate: GB.is_template[i], file: GB.file[i], total: 0, inSeveral: GB.several_ns[i], units: new Map(),
      keys: [], frontEnd: GB.ns[i], allUnits: GB.units[i], bodyUnits: undefined,
    });
  });
  const perUnit = GB.by_unit;
  perUnit.row.forEach((row, i) => {
    const g = groupMap.get(GB.group[row])!;
    (g.bodyUnits ??= new Map()).set(perUnit.unit[i], perUnit.ns[i]);
  });
  const inline = new Set(view.inline_functions);
  const FB = view.function_bodies;
  const fnBodies = new Map(FB.key.map((k, i) => [k, { ns: FB.ns[i], units: FB.units[i] }]));
  const F = view.functions;
  const fnMap = new Map<Sid, FnEntry>();
  for (let i = 0; i < F.unit.length; i++) {
    const k = F.key[i];
    const g = groupMap.get(F.group[i])!;
    const f = at(fnMap, k, () => {
      g.keys.push(k);
      return {
        key: k, name: F.name[i], group: g.group, isTemplate: g.isTemplate, file: F.file[i], line: F.line[i],
        total: 0, main: 0, units: new Map(), body: 0, bodies: fnBodies.get(k), inline: inline.has(k),
      };
    });
    f.total += F.passes_ns[i];
    f.main += F.main_ns[i];
    f.body += F.body_ns[i];
    add(f.units, F.unit[i], F.passes_ns[i]);
    g.total += F.passes_ns[i];
    add(g.units, F.unit[i], F.passes_ns[i]);
  }

  const T = view.timevars;
  const timevarMap = new Map<Sid, TimevarEntry>();
  T.name.forEach((name, i) => {
    const e = at(timevarMap, name, () => ({ name, wall: 0, units: 0 }));
    e.wall += T.wall_ns[i];
    e.units++;
  });

  // Headers: included files other than pseudo files and the units' sources.
  const sources = new Set(U.source);
  const bytesOf = new Map(view.header_bytes);
  const I = view.includes;
  const headerMap = new Map<Sid, HeaderEntry>();
  for (let i = 0; i < I.unit.length; i++) {
    const f = I.file[i];
    if (str(f).startsWith("<") || sources.has(f)) continue;
    const e = at(headerMap, f, () => ({ file: f, units: new Set<number>(), fromProject: false, bytes: bytesOf.get(f) }));
    e.units.add(I.unit[i]);
    if (I.from_project[i]) e.fromProject = true;
  }

  const groups = [...groupMap.values()].sort((a, b) => timeOf(b) - timeOf(a));
  return {
    view, nUnits, str, unitName, passName, wall, phase,
    units: [...Array(nUnits).keys()],
    unitsOf: (() => {
      const index = new Map<Sid, number[]>();
      U.source.forEach((s, u) => at(index, s, () => []).push(u));
      return (source: Sid) => index.get(source) ?? [];
    })(),
    fns: [...fnMap.values()].sort((a, b) => b.total - a.total),
    fnMap,
    fnByName: onlyByName(fnMap.values()),
    bodiesOf: (() => {
      const index = new Map<number, BodyNode[]>();
      const t = view.body_tree.units;
      bodyNodes(t, (n, row) => at(index, t.unit[row], () => []).push(n));
      return (unit: number | null) => index.get(unit ?? -1) ?? [];
    })(),
    bodiesIn: (() => {
      const index = new Map<Sid, BodyNode[]>();
      bodyNodes(view.body_tree.files, (n) => index.set(n.name, n.children));
      return (file: Sid) => index.get(file) ?? [];
    })(),
    groups,
    groupMap,
    timevars: [...timevarMap.values()].sort((a, b) => b.wall - a.wall),
    headers: [...headerMap.values()].filter((h) => h.fromProject),
    headerMap,
    below: (() => {
      const R = view.include_reach;
      const none: BelowEntry = { own: 0, total: 0, count: 0, units: 0 };
      const index = new Map(R.file.map((f, i) => [f, { own: R.own_ns[i], total: R.below_ns[i], count: R.below_files[i], units: R.units[i] }]));
      return (file: Sid) => index.get(file) ?? none;
    })(),
    belowByUnit: (() => {
      const R = view.include_reach.by_unit;
      const index = lazy(() => {
        const files = new Map<Sid, Map<number, { own: number; total: number }>>();
        R.unit.forEach((u, i) => at(files, R.file[i], () => new Map()).set(u, { own: R.own_ns[i], total: R.below_ns[i] }));
        return files;
      });
      return (file: Sid) => index().get(file) ?? new Map();
    })(),
    phases: view.phases.map((name, id) => ({ id, name, total: U.phases[id].reduce((a, b) => a + b, 0) })),
    fnRows: ranges(F.unit, nUnits),
    includeRows: ranges(I.unit, nUnits),
    timevarRows: ranges(T.unit, nUnits),
    passSelf: perPassNode(view, view.unit_passes.self_ns),
    passWhole: perPassNode(view, view.unit_passes.whole_ns),
    passByUnit: (() => {
      const t = view.unit_passes;
      const tree = view.pass_tree;
      const index = lazy(() => {
        const nodes = new Map<number, PerUnit>();
        t.node.forEach((n, i) => {
          for (let up = n; up >= 0; up = tree.parent[up]) add(at(nodes, up, () => new Map()), t.unit[i], t.self_ns[i]);
        });
        return nodes;
      });
      return (n: number) => index().get(n) ?? new Map();
    })(),
    passRuns: lazy(() => {
      const t = view.unit_passes;
      const runs = new Map<number, number>();
      t.node.forEach((n, i) => add(runs, n, t.count[i]));
      return runs;
    }),
    passFunctionsOf: (() => {
      const index = new Map<string, PassFunctions>();
      const t = view.pass_functions;
      const entry = (u: number, n: number) => at(index, u + ":" + n, () => ({ rows: [] }));
      for (let i = 0; i < t.node.length; i++) entry(t.unit[i], t.node[i]).rows.push([t.key[i], t.ns[i]]);
      const o = t.omitted;
      for (let i = 0; i < o.node.length; i++) entry(o.unit[i], o.node[i]).omitted = { count: o.count[i], ns: o.ns[i] };
      return (unit: number | null, node: number) => index.get((unit ?? -1) + ":" + node);
    })(),
    passesOf: (() => {
      const index = indexFunctionPasses(view);
      return (unit: number, key: Sid) => index.get(unit)?.get(key);
    })(),
  };
}
