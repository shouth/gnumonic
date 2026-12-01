// SPDX-License-Identifier: Apache-2.0
//
// Groups and sums the view's rows by the keys the CLI computed. Every total is
// defined as in the text reports (cli/src/summary.rs, functions.rs, headers.rs);
// nothing here depends on GCC's details.

import type { OnDemand, UnitTimes, BodyRows, FunctionOrigins, FunctionRequestChunk, FunctionRequested, FunctionPasses, PassFunctionRows, Sid, SourcePart, TemplateDetails, UnitDetails, UnitFrontEnd, View, RequestLines, RequestRows } from "./types";

/** Time per unit (unit index → ns). */
export type PerUnit = Map<number, number>;

export interface FnEntry {
  /** Its number, the same in all units. */
  key: number;
  name: Sid;
  group: Sid;
  file: Sid;
  line: number;
  total: number;
  units: PerUnit;
  /** The part of its optimization in GCC's list all_passes. */
  main: number;
  /** The front end's time in its body, in all units. */
  body: number;
  /** The same over all units, and in how many; undefined when not known. */
  bodies: { ns: number; units: number } | undefined;
  /** Declared inline, also by being defined in a class or constexpr. */
  inline: boolean;
  /** What it was compiled to: its instructions, and what inlining left of it in others; undefined when nothing. */
  code: { insns: number; units: number; ofInlined: number; inlinedCopies: number; inlinedInsns: number; inlinedUnits: number } | undefined;
}

/** What inlining left of one function in another, over all units. */
export interface Inlining {
  into: number;
  from: number;
  copies: number;
  insns: number;
  units: number;
}

export interface GroupEntry {
  group: Sid;
  isTemplate: boolean;
  file: Sid;
  total: number;
  /** The time of those of its functions that several units process. */
  inSeveral: number;
  units: PerUnit;
  keys: number[];
  /** The front end's time in the bodies of its instances, all of them. */
  frontEnd: number;
  /** The units with a body of it or optimizing it. */
  allUnits: number;
  /** The front end's time in each unit, of one that no unit optimizes. */
  bodyUnits: Map<number, number> | undefined;
}

/** A template or function, with what it makes the front end process. */
export interface TemplateEntry {
  name: Sid;
  /** Its row in the view. */
  row: number;
  /** The front end's time with what it requests, and the parts of it by what was being processed. */
  front: number;
  functions: number;
  classes: number;
  matching: number;
  variables: number;
  /** 0 a function, 1 a class, 3 a variable, 2 when it is only matched. */
  kind: number;
  file: Sid;
  line: number;
  /** Without what it requests. */
  own: number;
  samples: number;
  units: number;
  /** Distinct instances, and the part of the front end's time in those that several units have. */
  instances: number;
  several: number;
}

export interface TimevarEntry {
  name: Sid;
  wall: number;
  /** What GCC allocated in its collected heap under it. */
  memory: number;
  units: number;
}

export interface HeaderEntry {
  file: Sid;
  source: boolean;
  fromProject: boolean;
  bytes: number | null;
  /**
   * The front end's time for it, and for it with the files below it along all #include directives: reading them, their
   * functions' bodies and what they declare; not the instances of templates their lines request, which depend on what was
   * requested before (those are in the trees of requests).
   */
  own: number;
  total: number;
  /** Of those, the parts estimated from samples, and how many those are. */
  estimated: { own: [number, number]; total: [number, number] };
  /** Of those, reading (preprocessing). */
  read: { own: number; total: number };
  /** Optimizing the functions defined in it, but templates' instances, and with the files below it. */
  back: { own: number; total: number };
  /** How many files are below it, in any unit. */
  count: number;
  /** The times in each unit whose includes lead to it. */
  byUnit: Map<number, { own: number; total: number; back: { own: number; total: number } }>;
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
  /** [function key, ns]. */
  rows: [number, number][];
  omitted?: { count: number; ns: number };
}

/** Row range [start, end) of a column set, per unit. */
type Ranges = Int32Array;

export interface Model {
  view: View;
  nUnits: number;
  str(i: Sid): string;
  /** A file as it is shown: one from outside as the project includes it (<vector>), else its path. */
  fileName(file: Sid): string;
  unitName(u: number): string;
  /** A pass of the tree, told apart from those of the same name beside it. */
  passName(node: number): string;
  wall(u: number): number;
  /** The time in a phase, in a unit or over all units (null). */
  phase(index: number, unit: number | null): number;
  /** Units in record order. */
  units: number[];
  /** The units of a source. */
  unitsOf(source: Sid): number[];
  fns: FnEntry[];
  fnMap: Map<number, FnEntry>;
  groups: GroupEntry[];
  groupMap: Map<Sid, GroupEntry>;
  templates: TemplateEntry[];
  templateMap: Map<Sid, TemplateEntry>;
  /** The header a place ("path:line") is in, when it has a page. */
  timevars: TimevarEntry[];
  headers: HeaderEntry[];
  headerMap: Map<Sid, HeaderEntry>;
  /** The headers, and the sources of units that others include. */
  included: Map<Sid, HeaderEntry>;
  /** The time of reading the files a unit includes, or all units (null). */
  preprocessing(unit: number | null): number;
  fnRows: Ranges;
  includeRows: Ranges;
  timevarRows: Ranges;
  /** Whether the details of these units were read; what says so below needs them. */
  hasDetails(units: number[], template?: TemplateEntry, fn?: number, parts?: (keyof OnDemand)[]): boolean;
  readDetails(units: number[], template?: TemplateEntry, fn?: number, parts?: (keyof OnDemand)[]): Promise<void>;
  /** What a function requests first, in all: the time, the part estimated, from so many samples. */
  requested(key: number): { ns: number; estimated: number; samples: number } | undefined;
  /** What a function requests, once read; null when it requests nothing, or little. */
  requestsOf(key: number): FunctionRequested | null;
  /** Where a function is requested from first in each unit; read with its details. */
  originsOf(key: number): FunctionOrigins | null;
  /** Of a function's instructions, those of functions inlined into it, the largest first; not all (see the view). */
  inlinedInto(key: number): Inlining[];
  /** Copies inlining left of a function in others, the largest first; not all. */
  inlinedFrom(key: number): Inlining[];
  /** Groups of files by where the preprocessor found them, and the group of a file (of a function, a template or a header). */
  fileGroups: { name: string; system: boolean }[];
  groupOfFile(file: Sid): number | undefined;
  /** Where a file is in its group: the searched directory it is in, as shown ("" beside the sources). */
  underOfFile(file: Sid): string | undefined;
  /** The front end's time for a function in each unit, where its units' front ends are told (C++). */
  frontByUnit(key: number): UnitTimes | null;
  /** What was read of a template. */
  templateDetails(t: TemplateEntry): TemplateDetails;
  /** A function's passes in a unit (details); undefined when the report does not have them. */
  passesOf(unit: number, key: number): FnPasses | undefined;
  /** Self time of each pass node in a unit, or summed over all units (null). */
  passSelf(unit: number | null): Map<number, number>;
  /** The same for the part on units as a whole, not on a function. */
  passWhole(unit: number | null): Map<number, number>;
  /** A pass node's time including its nested passes, in each unit. */
  passByUnit(node: number): PerUnit;
  /** How many times each pass node ran, over all units. */
  passRuns(): Map<number, number>;
  /** The front end's time in function bodies by kind, in a unit (details) or over all units (null). */
  bodiesOf(unit: number | null): BodyNode[];
  /** What a unit's front end does outside of function bodies (details); null without samples. */
  /** A unit's front end by the files it is for, or all units' (null). */
  frontEndOf(unit: number | null): UnitFrontEnd | null;
  /** That of a header with a page: what is done for it, but reading it. */
  frontEndOfFile(file: Sid): UnitFrontEnd | null;
  /** The lines that request instances (read with the part "request-lines"). */
  requestLines(): RequestLines;
  /** What a line of "request-lines" requests (read with its part of "line-trees"). */
  lineTrees(line: number): { front: RequestRows; back: RequestRows };
  /** What a template's instances request (read with its part of "template-requests"); null when little. */
  templateRequestsOf(name: Sid): { front: RequestRows; back: RequestRows } | null;
  /** A unit's front end without garbage collection and gnumonic's own time. */
  frontEndWork(unit: number): number;
  /** The time of a unit's compiler run, but garbage collection and gnumonic's own; and of its optimization phases. */
  unitWork(unit: number): number;
  unitOptimization(unit: number): number;
  /** The same over all units for the functions defined in a file. */
  /** A function by its printed name, when no other has that (names have no parameters). */
  fnByName: Map<Sid, FnEntry>;
  /** The row of a file of the project in `sources`, which its source page is of. */
  sourceRow(file: Sid): number | undefined;
  /** The file of the project a place ("path:line") is in, and the line; undefined for other files. */
  sourceAt(place: string): { row: number; line: number } | undefined;
  /** What a file of the project has in it (read with the source page's parts). */
  sourceOf(row: number): SourcePart;
  /** The units whose compilers read a file: those it is the source of, or that include it. */
  unitsReading(file: Sid): number[];
  /** In a unit (details) or over all units (null). */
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

/** What is made of a model, only once as long as that is there. */
export function once<T>(make: (m: Model) => T): (m: Model) => T {
  const made = new WeakMap<Model, { value: T }>();
  return (m) => {
    let of = made.get(m);
    if (!of) made.set(m, (of = { value: make(m) }));
    return of.value;
  };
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
function bodyNodes(t: BodyRows): BodyNode[] {
  const nodes: BodyNode[] = [];
  const top: BodyNode[] = [];
  for (let i = 0; i < t.parent.length; i++) {
    const n: BodyNode = { level: t.level[i], name: t.name[i], ns: t.ns[i], bodies: t.bodies[i], units: t.units[i], children: [] };
    nodes.push(n);
    if (t.parent[i] >= 0) nodes[t.parent[i]].children.push(n);
    else top.push(n);
  }
  return top;
}

/** Pass times by function. */
function indexFunctionPasses(t: FunctionPasses): Map<number, FnPasses> {
  const index = new Map<number, FnPasses>();
  const entry = (k: number) => at(index, k, (): FnPasses => ({ nodes: [], omitted: [] }));
  t.key.forEach((k, i) => entry(k).nodes.push([t.node[i], t.self_ns[i]]));
  const o = t.omitted;
  o.key.forEach((k, i) => entry(k).omitted.push([o.parent[i], o.count[i], o.inclusive_ns[i]]));
  return index;
}

/** Functions by pass node. */
function indexPassFunctions(t: PassFunctionRows): Map<number, PassFunctions> {
  const index = new Map<number, PassFunctions>();
  const entry = (n: number) => at(index, n, (): PassFunctions => ({ rows: [] }));
  t.node.forEach((n, i) => entry(n).rows.push([t.key[i], t.ns[i]]));
  const o = t.omitted;
  o.node.forEach((n, i) => (entry(n).omitted = { count: o.count[i], ns: o.ns[i] }));
  return index;
}

/**
 * Functions by pass node, made from the passes of each function where those
 * are all there: each function's time in a node with the nodes under it, the
 * largest first.
 */
function passFunctionsOf(t: FunctionPasses, parent: number[]): PassFunctionRows {
  const inclusive = new Map<number, Map<number, number>>();
  t.key.forEach((key, i) => {
    for (let n = t.node[i]; n >= 0; n = parent[n]) {
      const of = at(inclusive, n, () => new Map<number, number>());
      of.set(key, (of.get(key) ?? 0) + t.self_ns[i]);
    }
  });
  const out: PassFunctionRows = { node: [], key: [], ns: [], omitted: { node: [], count: [], ns: [] } };
  for (const n of [...inclusive.keys()].sort((a, b) => a - b)) {
    const rows = [...inclusive.get(n)!].sort((a, b) => b[1] - a[1] || a[0] - b[0]);
    for (const [key, ns] of rows) {
      out.node.push(n);
      out.key.push(key);
      out.ns.push(ns);
    }
  }
  return out;
}

/** In how many parts what templates' instances request is (cli/src/requests.rs). */
export const TEMPLATE_CHUNKS = 32;

/** How many lines' trees a part of "line-trees" has (cli/src/requests.rs). */
export const LINE_CHUNK = 64;

/** The parts that only some pages show, as they are read. */
function onDemandParts(load: <K extends keyof OnDemand>(name: K) => Promise<OnDemand[K]>) {
  const read = new Map<keyof OnDemand, unknown>();
  const reading = new Map<keyof OnDemand, Promise<void>>();
  return {
    has: (names: (keyof OnDemand)[]) => names.every((n) => read.has(n)),
    read: (names: (keyof OnDemand)[]) => Promise.all(names.map((n) => at(reading, n, async () => void read.set(n, await load(n))))),
    of: <K extends keyof OnDemand>(name: K): OnDemand[K] => {
      if (!read.has(name)) throw new Error(`${name} was not read`);
      return read.get(name) as OnDemand[K];
    },
  };
}

/** The details of units, as they are read. */
function unitDetails(load: (unit: number) => Promise<UnitDetails>, passParent: number[]) {
  const index = (d: UnitDetails) => ({
    passes: lazy(() => indexFunctionPasses(d.function_passes)),
    functions: lazy(() => indexPassFunctions(d.pass_functions ?? passFunctionsOf(d.function_passes, passParent))),
    bodies: lazy(() => bodyNodes(d.body_tree)),
    frontEnd: d.front_end,
  });
  const read = new Map<number, ReturnType<typeof index>>();
  const reading = new Map<number, Promise<void>>();
  return {
    has: (units: number[]) => units.every((u) => read.has(u)),
    read: async (units: number[]) => {
      await Promise.all(units.map((u) => at(reading, u, async () => void read.set(u, index(await load(u))))));
    },
    of: (unit: number) => {
      const d = read.get(unit);
      if (!d) throw new Error(`the details of unit ${unit} were not read`);
      return d;
    },
  };
}

/** GCC's phases that optimize, between the front end and writing the output. */
const OPTIMIZATION_PHASES = new Set(["lowering", "ipa", "late_ipa", "optimize_codegen"]);

/** The front end's time in a function's body and that of its optimization. */
export const timeOfFn = (f: FnEntry) => f.total + Math.max(f.bodies?.ns ?? 0, f.body);

/** The front end's and optimization time of a function or template. */
export const timeOf = (g: GroupEntry) => g.total + g.frontEnd;

function onlyByName(fns: Iterable<FnEntry>): Map<Sid, FnEntry> {
  const byName = new Map<Sid, FnEntry | null>();
  for (const f of fns) byName.set(f.name, byName.has(f.name) ? null : f);
  return new Map([...byName].filter((e): e is [Sid, FnEntry] => e[1] !== null));
}

/** The details of templates, as they are read. */
function templateDetails(load: (row: number) => Promise<TemplateDetails>) {
  const read = new Map<number, TemplateDetails>();
  const reading = new Map<number, Promise<void>>();
  return {
    has: (t: TemplateEntry | undefined) => !t || read.has(t.row),
    read: async (t: TemplateEntry | undefined) => {
      if (t) await at(reading, t.row, async () => void read.set(t.row, await load(t.row)));
    },
    of: (t: TemplateEntry) => {
      const d = read.get(t.row);
      if (!d) throw new Error(`the details of template ${t.row} were not read`);
      return d;
    },
  };
}

/** How many parts what functions request is in (cli/src/requests.rs). */
const FUNCTION_CHUNKS = 32;

/** What functions request, as the parts are read. */
function functionRequests(load: (chunk: number) => Promise<FunctionRequestChunk>, strings: string[]) {
  const read = new Map<number, Map<number, FunctionRequested>>();
  const origins = new Map<number, Map<number, FunctionOrigins>>();
  const reading = new Map<number, Promise<void>>();
  const chunk = (key: number) => key % FUNCTION_CHUNKS;
  return {
    has: (key: number | undefined) => key === undefined || read.has(chunk(key)),
    read: async (key: number | undefined) => {
      if (key === undefined) return;
      const c = chunk(key);
      await at(reading, c, async () => {
        const part = await load(c);
        read.set(c, new Map(part.key.map((k, i) => [k, { all: part.requests[i], strings }])));
        origins.set(c, new Map(part.origin_key.map((k, i) => [k, { rows: part.origins[i], strings }])));
      });
    },
    of: (key: number) => {
      const part = read.get(chunk(key));
      if (!part) throw new Error(`what function ${key} requests was not read`);
      return part.get(key) ?? null;
    },
    origins: (key: number) => origins.get(chunk(key))?.get(key) ?? null,
  };
}

/** What a function requests, of those that request at least 10 ms. */
function requestsOf(of: FunctionRequested | null): FunctionRequested | null {
  return of && of.all.tree.parent.length > 0 ? of : null;
}

export function buildModel(
  view: View,
  loadUnit: (unit: number) => Promise<UnitDetails>,
  loadTemplate: (row: number) => Promise<TemplateDetails>,
  loadRequests: (chunk: number) => Promise<FunctionRequestChunk>,
  loadOnDemand: <K extends keyof OnDemand>(name: K) => Promise<OnDemand[K]>,
): Model {
  const details = unitDetails(loadUnit, view.pass_tree.parent);
  const onDemand = onDemandParts(loadOnDemand);
  const ofFunctions = functionRequests(loadRequests, view.strings);
  const ofTemplates = templateDetails(loadTemplate);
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

  // Functions and templates, and the functions optimized.
  const GB = view.groups;
  const groupMap = new Map<Sid, GroupEntry>();
  GB.group.forEach((group, i) => {
    groupMap.set(group, {
      group, isTemplate: GB.is_template[i], file: GB.file[i], total: 0, inSeveral: GB.several_ns[i], units: new Map(),
      keys: [], frontEnd: GB.front_end_ns[i], allUnits: GB.units[i], bodyUnits: undefined,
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
  const FC = view.function_code;
  const fnCode = new Map(
    FC.key.map((k, i) => [k, { insns: FC.insns[i], units: FC.units[i], ofInlined: FC.of_inlined[i], inlinedCopies: FC.inlined_copies[i], inlinedInsns: FC.inlined_insns[i], inlinedUnits: FC.inlined_units[i] }]),
  );
  const F = view.functions;
  const fnMap = new Map<number, FnEntry>();
  for (let i = 0; i < F.unit.length; i++) {
    const k = F.key[i];
    const g = groupMap.get(F.group[i])!;
    const f = at(fnMap, k, () => {
      g.keys.push(k);
      return {
        key: k, name: F.name[i], group: g.group, file: F.file[i], line: F.line[i],
        total: 0, main: 0, units: new Map(), body: 0, bodies: fnBodies.get(k), inline: inline.has(k), code: fnCode.get(k),
      };
    });
    f.total += F.passes_ns[i];
    f.main += F.main_ns[i];
    f.body += F.body_ns[i];
    g.total += F.passes_ns[i];
    add(f.units, F.unit[i], F.passes_ns[i]);
    add(g.units, F.unit[i], F.passes_ns[i]);
  }
  // Those that no unit optimizes: only their bodies.
  const N = view.unoptimized;
  N.key.forEach((k, i) => {
    const g = groupMap.get(N.group[i]);
    if (!g || fnMap.has(k)) return;
    g.keys.push(k);
    fnMap.set(k, {
      key: k, name: N.name[i], group: g.group, file: N.file[i], line: N.line[i],
      total: 0, main: 0, units: new Map(), body: 0, bodies: fnBodies.get(k), inline: inline.has(k), code: fnCode.get(k),
    });
  });

  const T = view.timevars;
  const timevarMap = new Map<Sid, TimevarEntry>();
  T.name.forEach((name, i) => {
    const e = at(timevarMap, name, () => ({ name, wall: 0, memory: 0, units: 0 }));
    e.wall += T.wall_ns[i];
    e.memory += T.ggc_bytes[i];
    e.units++;
  });

  const P = view.templates;
  const templates = P.name.map((name, row): TemplateEntry => {
    const [functions, classes, matching, variables] = P.front.map((f) => f[row]);
    return {
      name, row, front: functions + classes + matching + variables, functions, classes, matching, variables,
      own: P.own_ns[row], samples: P.samples[row], units: P.units[row],
      kind: P.kind[row], file: P.file[row], line: P.line[row],
      instances: P.instances[row], several: P.several_ns[row],
    };
  });

  const H = view.headers;
  const included: HeaderEntry[] = H.file.map((file, i) => ({
    file, source: H.source[i], fromProject: H.from_project[i], bytes: H.bytes[i],
    own: H.own_ns[i] + H.front_own_ns[i], total: H.below_ns[i] + H.front_below_ns[i], count: H.below_files[i], byUnit: new Map(),
    estimated: { own: [H.front_own_estimated_ns[i], H.front_own_samples[i]], total: [H.front_below_estimated_ns[i], H.front_below_samples[i]] },
    read: { own: H.own_ns[i], total: H.below_ns[i] },
    back: { own: H.back_own_ns[i], total: H.back_below_ns[i] },
  }));
  const B = H.by_unit;
  B.row.forEach((row, i) => included[row].byUnit.set(B.unit[i], { own: B.own_ns[i] + B.front_own_ns[i], total: B.below_ns[i] + B.front_below_ns[i], back: { own: B.back_own_ns[i], total: B.back_below_ns[i] } }));

  const headers = included.filter((h) => !h.source);
  const groups = [...groupMap.values()].sort((a, b) => timeOf(b) - timeOf(a));
  const templateMap = new Map(templates.map((t) => [t.name, t]));
  const headerMap = new Map(headers.map((h) => [h.file, h]));
  return {
    view, nUnits, str, unitName, passName, wall,
    fileName: (() => {
      const spelled = new Map(view.spelled.file.map((f, i) => [f, view.spelled.name[i]]));
      return (file: Sid) => str(spelled.get(file) ?? file);
    })(),
    phase: (p, u) => (u === null ? U.phases[p].reduce((a, b) => a + b, 0) : U.phases[p][u]),
    units: [...Array(nUnits).keys()],
    unitsOf: (() => {
      const index = new Map<Sid, number[]>();
      U.source.forEach((s, u) => at(index, s, () => []).push(u));
      return (source: Sid) => index.get(source) ?? [];
    })(),
    fns: [...fnMap.values()].sort((a, b) => b.total - a.total),
    fnMap,
    fnByName: onlyByName(fnMap.values()),
    sourceRow: (() => {
      const rows = new Map(view.sources.file.map((f, i) => [f, i]));
      return (file: Sid) => rows.get(file);
    })(),
    sourceAt: (() => {
      const rows = lazy(() => new Map(view.sources.file.map((f, i) => [str(f), i] as const)));
      return (place: string) => {
        const at = place.lastIndexOf(":");
        const row = rows().get(place.slice(0, at));
        const line = Number(place.slice(at + 1));
        return row !== undefined && line > 0 ? { row, line } : undefined;
      };
    })(),
    sourceOf: (row) => onDemand.of(`source-${row}`),
    unitsReading: (() => {
      const index = lazy(() => {
        const of = new Map<Sid, Set<number>>();
        U.source.forEach((s, u) => at(of, s, () => new Set()).add(u));
        const I = view.includes;
        I.file.forEach((f, i) => at(of, f, () => new Set()).add(I.unit[i]));
        return of;
      });
      return (file: Sid) => [...(index().get(file) ?? [])].sort((a, b) => a - b);
    })(),
    bodiesOf: (() => {
      const all = lazy(() => bodyNodes(view.body_tree.all));
      return (unit: number | null) => (unit === null ? all() : details.of(unit).bodies());
    })(),
    frontEndOf: (unit) => (unit === null ? onDemand.of("front-end") : details.of(unit).frontEnd),
    requestLines: () => onDemand.of("request-lines"),
    templateRequestsOf: (name) => {
      const part = onDemand.of(`template-requests-${name % TEMPLATE_CHUNKS}`);
      const i = part.name.indexOf(name);
      return i < 0 ? null : { front: part.front[i], back: part.back[i] };
    },
    lineTrees: (line) => {
      const part = onDemand.of(`line-trees-${Math.floor(line / LINE_CHUNK)}`);
      return { front: part.front[line % LINE_CHUNK], back: part.back[line % LINE_CHUNK] };
    },
    frontEndOfFile: (() => {
      const index = lazy(() => {
        const F = onDemand.of("header-trees");
        return new Map(F.files.map((f, i) => [f, F.trees[i]]));
      });
      return (file: Sid) => index().get(file) ?? null;
    })(),
    frontEndWork: (() => {
      const p = view.phases.findIndex((x) => x.name === "frontend");
      const U = view.units;
      return (u: number) => U.phases[p][u] - U.gc_phases[p][u] - U.own_phases[p][u];
    })(),
    unitWork: (u: number) => {
      const U = view.units;
      return view.phases.reduce((a, _, p) => a + U.phases[p][u] - U.gc_phases[p][u] - U.own_phases[p][u], 0);
    },
    unitOptimization: (u: number) => {
      const U = view.units;
      return view.phases.reduce((a, x, p) => (OPTIMIZATION_PHASES.has(x.name) ? a + U.phases[p][u] - U.gc_phases[p][u] - U.own_phases[p][u] : a), 0);
    },
    groups,
    groupMap,
    templates,
    templateMap,
    timevars: [...timevarMap.values()].sort((a, b) => b.wall - a.wall),
    headers: headers.filter((h) => h.fromProject),
    headerMap,
    included: new Map(included.map((h) => [h.file, h])),
    preprocessing: (() => {
      const byUnit: PerUnit = new Map();
      const I = view.includes;
      I.unit.forEach((u, i) => I.parent[i] < 0 && add(byUnit, u, I.preprocess_ns[i]));
      const all = [...byUnit.values()].reduce((a, b) => a + b, 0);
      return (unit: number | null) => (unit === null ? all : byUnit.get(unit) ?? 0);
    })(),
    fnRows: ranges(F.unit, nUnits),
    includeRows: ranges(view.includes.unit, nUnits),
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
      const all = new Map<number, Map<number, PassFunctions>>();
      const ofAll = (node: number) => at(all, node, () => indexPassFunctions(onDemand.of(`pass-functions-${node}`)));
      return (unit: number | null, node: number) => {
        // A pass not in the tree has none (its page tells it is not found).
        if (node >= view.pass_tree.parent.length) return undefined;
        return (unit === null ? ofAll(node) : details.of(unit).functions()).get(node);
      };
    })(),
    hasDetails: (units, template, fn, parts = []) => details.has(units) && ofTemplates.has(template) && ofFunctions.has(fn) && onDemand.has(parts),
    readDetails: async (units, template, fn, parts = []) =>
      void (await Promise.all([details.read(units), ofTemplates.read(template), ofFunctions.read(fn), onDemand.read(parts)])),
    requestsOf: (key) => requestsOf(ofFunctions.of(key)),
    originsOf: (key) => ofFunctions.origins(key),
    fileGroups: view.file_groups.name.map((n, i) => ({ name: str(n), system: view.file_groups.system[i] })),
    groupOfFile: (() => {
      const G = view.file_groups;
      const of = new Map(G.file.map((f, i) => [f, G.group[i]]));
      return (file: Sid) => of.get(file);
    })(),
    underOfFile: (() => {
      const G = view.file_groups;
      const of = new Map(G.file.map((f, i) => [f, G.under[i]]));
      return (file: Sid) => {
        const u = of.get(file);
        return u === undefined ? undefined : str(u);
      };
    })(),
    ...(() => {
      const I = view.function_inlinings;
      const into = new Map<number, Inlining[]>();
      const from = new Map<number, Inlining[]>();
      I.into.forEach((k, i) => {
        const e = { into: k, from: I.from[i], copies: I.copies[i], insns: I.insns[i], units: I.units[i] };
        at(into, k, () => []).push(e);
        at(from, e.from, () => []).push(e);
      });
      for (const list of from.values()) list.sort((a, b) => b.insns - a.insns);
      return { inlinedInto: (key: number) => into.get(key) ?? [], inlinedFrom: (key: number) => from.get(key) ?? [] };
    })(),
    frontByUnit: (key) => ofFunctions.of(key)?.all.units ?? null,
    requested: (() => {
      const R = view.requested;
      const index = new Map(R.key.map((k, i) => [k, i]));
      return (key: number) => {
        const i = index.get(key);
        return i === undefined ? undefined : { ns: R.ns[i], estimated: R.estimated_ns[i], samples: R.samples[i] };
      };
    })(),
    templateDetails: ofTemplates.of,
    passesOf: (unit, key) => details.of(unit).passes().get(key),
  };
}
