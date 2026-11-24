// SPDX-License-Identifier: Apache-2.0
//
// Groups and sums the view's rows by the keys the CLI computed. Every total is
// defined as in the text reports (cli/src/summary.rs, functions.rs, causes.rs);
// nothing here depends on GCC's details.

import type { BodyRows, IncludeCost, Sid, View } from "./types";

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
  /** Declared inline, also by being defined in a class or constexpr; undefined when not recorded. */
  inline: boolean | undefined;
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
  /** The front end's time in the bodies of its instances, all of them, and how many bodies. */
  bodies: { ns: number; count: number } | undefined;
  /** The units with a body of it or optimizing it. */
  allUnits: number;
  /** The front end's time in each unit, of one that no unit optimizes. */
  bodyUnits: Map<number, number> | undefined;
}

export interface PassEntry {
  id: number;
  name: Sid;
  kind: Sid;
  self: number;
  count: number;
  units: PerUnit;
}

export interface TimevarEntry {
  name: string;
  wall: number;
  units: PerUnit;
}

export interface HeaderEntry {
  file: Sid;
  /** The units reading it. */
  units: Set<number>;
  fromProject: boolean;
  bytes: number | undefined;
  cost: IncludeCost | undefined;
}

/** What is below a header, along all #include directives (see IncludeReach). */
export interface BelowEntry {
  own: number;
  total: number;
  count: number;
  units: number;
  unknownUnits: number;
  files: { file: Sid; ns: number; units: number }[];
  omitted?: { count: number; ns: number };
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

/** Row range [start, end) of a column set, per unit. */
type Ranges = Int32Array;

export interface Model {
  view: View;
  nUnits: number;
  str(i: Sid): string;
  unitName(u: number): string;
  wall(u: number): number;
  phase(name: string, u: number): number;
  backend(u: number): number;
  /** Units in record order. */
  units: number[];
  /** The units of a source. */
  unitsOf(source: Sid): number[];
  fns: FnEntry[];
  fnMap: Map<Sid, FnEntry>;
  groups: GroupEntry[];
  groupMap: Map<Sid, GroupEntry>;
  passes: PassEntry[];
  passMap: Map<number, PassEntry>;
  timevars: TimevarEntry[];
  timevarMap: Map<string, TimevarEntry>;
  timevarUnits: number;
  headers: HeaderEntry[];
  /** What is below a file; undefined when the report does not have it. */
  below(file: Sid): BelowEntry | undefined;
  /** The time preprocessing a file itself and all below it, in each unit whose includes lead to it. */
  belowByUnit(file: Sid): Map<number, { own: number; total: number }>;
  headerMap: Map<Sid, HeaderEntry>;
  phases: PhaseEntry[];
  fnRows: Ranges;
  passRows: Ranges;
  includeRows: Ranges;
  timevarRows: Ranges;
  /** A function's passes in a unit; undefined when the report has none. */
  passesOf(unit: number, key: Sid): FnPasses | undefined;
  /** Self time of each pass node in a unit, or summed over all units (null). */
  passSelf(unit: number | null): Map<number, number>;
  /** The same for the part on units as a whole, not on a function. */
  passWhole(unit: number | null): Map<number, number>;
  /** A pass node's time including its nested passes, in each unit. */
  passByUnit(node: number): Map<number, number>;
  /** How many times each pass node ran, over all units. */
  passRuns(): Map<number, number>;
  /** The front end's time in function bodies by kind, in a unit or over all units (null); empty when the report has none. */
  bodiesOf(unit: number | null): BodyNode[];
  /** The same over all units for the functions defined in a file. */
  bodiesIn(file: Sid): BodyNode[];
  /** A function by its printed name, when no other has that (names have no parameters). */
  fnByName: Map<Sid, FnEntry>;
  /** The functions with the most time in a pass node, and what the report left out. */
  passFunctionsOf(unit: number | null, node: number): { rows: [Sid, number][]; omitted?: { count: number; ns: number } } | undefined;
}

/** Why a row is "not in this report": the list's limit, and how to keep everything. */
export function limitNote(view: View, list: string, what: string): string {
  const limit = view.limits?.find(([name]) => name === list)?.[1];
  const kept = limit === null || limit === undefined ? "" : `This report keeps ${limit} ${what}; `;
  return `${kept}gnumonic report --html --limit ${list}=all keeps them all (--limit all: every list).`;
}

function add(m: PerUnit, u: number, ns: number) {
  m.set(u, (m.get(u) ?? 0) + ns);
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
function perPassNode(view: View, column: number[] | undefined) {
  const byUnit = new Map<number, Map<number, number>>();
  const t = view.unit_passes;
  if (t && column) {
    for (let i = 0; i < t.node.length; i++) {
      for (const u of [t.unit[i], -1]) {
        let mm = byUnit.get(u);
        if (!mm) byUnit.set(u, (mm = new Map()));
        mm.set(t.node[i], (mm.get(t.node[i]) ?? 0) + column[i]);
      }
    }
  }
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
  const entry = (u: number, k: Sid) => {
    let byKey = index.get(u);
    if (!byKey) index.set(u, (byKey = new Map()));
    let e = byKey.get(k);
    if (!e) byKey.set(k, (e = { nodes: [], omitted: [] }));
    return e;
  };
  const t = view.function_passes;
  if (!t || !view.pass_tree) return index;
  for (let i = 0; i < t.key.length; i++) entry(t.unit[i], t.key[i]).nodes.push([t.node[i], t.self_ns[i]]);
  const o = t.omitted;
  for (let i = 0; i < o.key.length; i++) entry(o.unit[i], o.key[i]).omitted.push([o.parent[i], o.count[i], o.inclusive_ns[i]]);
  return index;
}

/** The front end's and optimization time of a function or template. */
export const timeOf = (g: GroupEntry) => g.total + (g.bodies?.ns ?? 0);

function onlyByName(fns: Iterable<FnEntry>): Map<Sid, FnEntry> {
  const byName = new Map<Sid, FnEntry | null>();
  for (const f of fns) byName.set(f.name, byName.has(f.name) ? null : f);
  return new Map([...byName].filter((e): e is [Sid, FnEntry] => e[1] !== null));
}

function add2(m: Map<number, Map<number, number>>, row: number, unit: number, ns: number) {
  let u = m.get(row);
  if (!u) m.set(row, (u = new Map()));
  u.set(unit, ns);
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
  const wall = (u: number) => U.end_ns[u] - U.start_ns[u];
  const phaseIndex = new Map(view.phases.map((p, i) => [p, i]));
  const phase = (name: string, u: number) => {
    const i = phaseIndex.get(name);
    return i === undefined ? 0 : U.phases[i][u];
  };
  const backend = (u: number) => BACKEND.reduce((a, p) => a + phase(p, u), 0);

  // Functions, by key and by group.
  const GB = view.group_bodies;
  const groupBodies = new Map(GB?.group.map((g, i) => [g, { ns: GB.ns[i], count: GB.bodies[i] }]));
  const inline = view.inline_functions && new Set(view.inline_functions);
  const FB = view.function_bodies;
  const fnBodies = new Map(FB?.key.map((k, i) => [k, { ns: FB.ns[i], units: FB.units[i] }]));
  const F = view.functions;
  const fnMap = new Map<Sid, FnEntry>();
  const groupMap = new Map<Sid, GroupEntry>();
  for (let i = 0; i < F.unit.length; i++) {
    const k = F.key[i];
    let f = fnMap.get(k);
    if (!f) {
      f = {
        key: k, name: F.name[i], group: F.group[i], isTemplate: F.is_template[i],
        file: F.file[i], line: F.line[i], total: 0, main: 0, units: new Map(), body: 0,
        bodies: fnBodies.get(k), inline: inline?.has(k),
      };
      fnMap.set(k, f);
    }
    f.total += F.passes_ns[i];
    f.main += F.main_ns[i];
    f.body += F.body_ns?.[i] ?? 0;
    add(f.units, F.unit[i], F.passes_ns[i]);
    const gk = F.group[i];
    let g = groupMap.get(gk);
    if (!g) {
      g = { group: gk, isTemplate: F.is_template[i], file: F.file[i], total: 0, inSeveral: 0, units: new Map(), keys: [], bodies: groupBodies.get(gk), allUnits: 0, bodyUnits: undefined };
      groupMap.set(gk, g);
    }
    g.total += F.passes_ns[i];
    add(g.units, F.unit[i], F.passes_ns[i]);
  }
  for (const f of fnMap.values()) {
    const g = groupMap.get(f.group)!;
    g.keys.push(f.key);
  }

  // Those that no unit optimizes, and how many units all of them are in.
  const perUnit = new Map<number, Map<number, number>>();
  for (let i = 0; GB?.by_unit && i < GB.by_unit.row.length; i++) add2(perUnit, GB.by_unit.row[i], GB.by_unit.unit[i], GB.by_unit.ns[i]);
  for (let i = 0; GB && i < GB.group.length; i++) {
    let g = groupMap.get(GB.group[i]);
    if (!g) {
      g = { group: GB.group[i], isTemplate: GB.is_template[i], file: GB.file[i], total: 0, inSeveral: 0, units: new Map(), keys: [], bodies: groupBodies.get(GB.group[i]), allUnits: 0, bodyUnits: perUnit.get(i) };
      groupMap.set(GB.group[i], g);
    }
    g.allUnits = GB.units[i];
    g.inSeveral = GB.several_ns[i];
  }
  for (const g of groupMap.values()) g.allUnits ||= g.units.size;

  // Passes, by (name, kind).
  const P = view.passes;
  const passIndex = new Map<string, PassEntry>();
  const passes: PassEntry[] = [];
  for (let i = 0; i < P.unit.length; i++) {
    const k = P.name[i] + "/" + P.kind[i];
    let e = passIndex.get(k);
    if (!e) {
      e = { id: passes.length, name: P.name[i], kind: P.kind[i], self: 0, count: 0, units: new Map() };
      passIndex.set(k, e);
      passes.push(e);
    }
    e.self += P.self_ns[i];
    e.count += P.count[i];
    add(e.units, P.unit[i], P.self_ns[i]);
  }

  // Top-level timevars, without TOTAL and the phase timers.
  const T = view.timevars;
  const timevarMap = new Map<string, TimevarEntry>();
  const timevarUnitSet = new Set<number>();
  for (let i = 0; i < T.unit.length; i++) {
    timevarUnitSet.add(T.unit[i]);
    if (T.parent[i] >= 0) continue;
    const name = str(T.name[i]);
    if (name === "TOTAL" || name.startsWith("phase ")) continue;
    let e = timevarMap.get(name);
    if (!e) {
      e = { name, wall: 0, units: new Map() };
      timevarMap.set(name, e);
    }
    e.wall += T.wall_ns[i];
    add(e.units, T.unit[i], T.wall_ns[i]);
  }

  // Headers: included files other than pseudo files and the units' sources.
  const sources = new Set(U.source);
  const bytesOf = new Map(view.header_bytes);
  const costs = new Map(view.include_costs.map((c) => [c.header, c]));
  const I = view.includes;
  const headerMap = new Map<Sid, HeaderEntry>();
  for (let i = 0; i < I.unit.length; i++) {
    const f = I.file[i];
    if (str(f).startsWith("<") || sources.has(f)) continue;
    let e = headerMap.get(f);
    if (!e) {
      e = {
        file: f, units: new Set(), fromProject: false,
        bytes: bytesOf.get(f), cost: costs.get(str(f)),
      };
      headerMap.set(f, e);
    }
    e.units.add(I.unit[i]);
    if (I.from_project[i]) e.fromProject = true;
  }

  const groups = [...groupMap.values()].sort((a, b) => timeOf(b) - timeOf(a));
  return {
    view, nUnits, str, unitName, wall, phase, backend,
    units: [...Array(nUnits).keys()],
    unitsOf: (() => {
      const index = new Map<Sid, number[]>();
      U.source.forEach((s, u) => {
        const list = index.get(s);
        if (list) list.push(u);
        else index.set(s, [u]);
      });
      return (source: Sid) => index.get(source) ?? [];
    })(),
    fns: [...fnMap.values()].sort((a, b) => b.total - a.total),
    fnMap,
    fnByName: onlyByName(fnMap.values()),
    bodiesOf: (() => {
      const index = new Map<number, BodyNode[]>();
      const t = view.body_tree?.units;
      if (t) {
        bodyNodes(t, (n, row) => {
          const kinds = index.get(t.unit[row]);
          if (kinds) kinds.push(n);
          else index.set(t.unit[row], [n]);
        });
      }
      return (unit: number | null) => index.get(unit ?? -1) ?? [];
    })(),
    bodiesIn: (() => {
      const index = new Map<Sid, BodyNode[]>();
      if (view.body_tree) bodyNodes(view.body_tree.files, (n) => index.set(n.name, n.children));
      return (file: Sid) => index.get(file) ?? [];
    })(),
    groups,
    groupMap,
    passMap: new Map(passes.map((p) => [p.id, p])),
    passes: [...passes].sort((a, b) => b.self - a.self),
    timevars: [...timevarMap.values()].sort((a, b) => b.wall - a.wall),
    timevarMap,
    timevarUnits: timevarUnitSet.size,
    headers: [...headerMap.values()].filter((h) => h.fromProject),
    headerMap,
    below: (() => {
      let index: Map<Sid, BelowEntry> | null = null;
      return (file: Sid) => {
        const R = view.include_reach;
        if (!R) return undefined;
        if (!index) {
          const rows: BelowEntry[] = R.file.map((_, i) => ({
            own: R.own_ns[i], total: R.below_ns[i], count: R.below_files[i],
            units: R.units[i], unknownUnits: R.unknown_units[i], files: [],
          }));
          const B = R.below;
          for (let i = 0; i < B.of.length; i++) rows[B.of[i]].files.push({ file: B.file[i], ns: B.ns[i], units: B.units[i] });
          const O = B.omitted;
          for (let i = 0; i < O.of.length; i++) rows[O.of[i]].omitted = { count: O.count[i], ns: O.ns[i] };
          index = new Map(R.file.map((f, i) => [f, rows[i]]));
        }
        return index.get(file);
      };
    })(),
    belowByUnit: (() => {
      const none = new Map<number, { own: number; total: number }>();
      let index: Map<Sid, Map<number, { own: number; total: number }>> | null = null;
      return (file: Sid) => {
        if (!index) {
          index = new Map();
          const R = view.include_reach?.by_unit;
          for (let i = 0; R && i < R.unit.length; i++) {
            let units = index.get(R.file[i]);
            if (!units) index.set(R.file[i], (units = new Map()));
            units.set(R.unit[i], { own: R.own_ns[i], total: R.below_ns[i] });
          }
        }
        return index.get(file) ?? none;
      };
    })(),
    phases: view.phases.map((name, id) => ({ id, name, total: U.phases[id].reduce((a, b) => a + b, 0) })),
    fnRows: ranges(F.unit, nUnits),
    passRows: ranges(P.unit, nUnits),
    includeRows: ranges(I.unit, nUnits),
    timevarRows: ranges(T.unit, nUnits),
    passSelf: perPassNode(view, view.unit_passes?.self_ns),
    passWhole: perPassNode(view, view.unit_passes?.whole_ns),
    passByUnit: (() => {
      let index: Map<number, Map<number, number>> | null = null;
      return (n: number) => {
        if (!index) {
          index = new Map();
          const t = view.unit_passes;
          const tree = view.pass_tree;
          if (t && tree) {
            for (let i = 0; i < t.node.length; i++) {
              for (let at = t.node[i]; at >= 0; at = tree.parent[at]) {
                let mm = index.get(at);
                if (!mm) index.set(at, (mm = new Map()));
                mm.set(t.unit[i], (mm.get(t.unit[i]) ?? 0) + t.self_ns[i]);
              }
            }
          }
        }
        return index.get(n) ?? new Map();
      };
    })(),
    passRuns: (() => {
      let runs: Map<number, number> | null = null;
      return () => {
        if (!runs) {
          runs = new Map();
          const t = view.unit_passes;
          if (t) for (let i = 0; i < t.node.length; i++) runs.set(t.node[i], (runs.get(t.node[i]) ?? 0) + t.count[i]);
        }
        return runs;
      };
    })(),
    passFunctionsOf: (() => {
      type E = { rows: [Sid, number][]; omitted?: { count: number; ns: number } };
      const index = new Map<string, E>();
      const t = view.pass_functions;
      const entry = (u: number, n: number) => {
        const k = u + ":" + n;
        let e = index.get(k);
        if (!e) index.set(k, (e = { rows: [] }));
        return e;
      };
      if (t) {
        for (let i = 0; i < t.node.length; i++) entry(t.unit[i], t.node[i]).rows.push([t.key[i], t.ns[i]]);
        const o = t.omitted;
        for (let i = 0; i < o.node.length; i++) entry(o.unit[i], o.node[i]).omitted = { count: o.count[i], ns: o.ns[i] };
      }
      return (unit: number | null, node: number) => index.get((unit ?? -1) + ":" + node);
    })(),
    passesOf: (() => {
      const index = indexFunctionPasses(view);
      return (unit: number, key: Sid) => index.get(unit)?.get(key);
    })(),
  };
}
