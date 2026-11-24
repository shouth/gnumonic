// SPDX-License-Identifier: Apache-2.0
//
// The embedded view data (gnumonic.view/1), as built by cli/src/view.rs.
// Columns are parallel arrays; strings are indices into `strings` (-1: none).

export type Sid = number;

export interface View {
  schema: "gnumonic.view/1";
  strings: string[];
  build: Build;
  /** Phase names, in the order of `units.phases` rows. */
  phases: string[];
  units: Units;
  functions: Functions;
  /** GCC's pass pipeline, one node per pass instance; absent in older reports. */
  pass_tree?: PassTree;
  /** Each unit's passes on the tree: self time and runs of each node. */
  unit_passes?: { unit: number[]; node: number[]; self_ns: number[]; /** On the unit as a whole, not on a function; absent in older reports. */ whole_ns?: number[]; gc_ns?: number[]; count: number[] };
  /** For each pass node, the functions with the most time in it (inclusive), per unit and over all units (unit -1). */
  pass_functions?: {
    unit: number[];
    node: number[];
    key: Sid[];
    ns: number[];
    omitted: { unit: number[]; node: number[]; count: number[]; ns: number[] };
  };
  /** Pass times of each function (by key) in each unit, as many as the report keeps. */
  function_passes?: FunctionPasses;
  /** The front end's time in function bodies; absent in older reports. */
  body_tree?: BodyTrees | null;
  /** The front end's time in the bodies of a function's or template's instances (not its definition) over all units, of all of them, also those no unit optimizes. */
  group_bodies?: GroupBodies;
  /** The front end's time in the bodies of optimized functions, over all units; functions that cannot be told apart are not here. Absent in older reports. */
  /** Keys of optimized functions declared inline, also by being defined in a class or constexpr; absent in older reports. */
  inline_functions?: Sid[];
  function_bodies?: { key: Sid[]; ns: number[]; units: number[] };
  /** The limits the report was made with, by list (null: all). */
  limits?: [string, number | null][];
  passes: Passes;
  includes: Includes;
  /** The includes the project's files have: edges, and each unit's edges; absent in older reports. */
  project_graph?: { from: Sid[]; to: Sid[]; to_project: boolean[]; unit: number[]; edge: number[]; read: boolean[]; };
  /** What is below each included file, along all #include directives; absent in older reports. */
  include_reach?: IncludeReach;
  /** [display path, size in bytes] */
  header_bytes: [Sid, number][];
  timevars: Timevars;
  include_costs: IncludeCost[];
}

export interface Build {
  command: string[];
  exit: { code: number } | { signal: number } | null;
  project_root: string;
  ccache: boolean;
  timevar_units: number;
  unmeasured: { version: string; target: string; reason: string }[];
  wall_ns: number;
  cpus: number;
  compiler_runs: number;
  failed_runs: number;
  compiler_wall_ns: number;
  compiler_cpu_ns: number;
  gc_ns: number;
  compiler_busy_ns: number;
  average_parallelism: number;
  max_parallelism: number;
  max_peak_rss_bytes: number;
  max_concurrent_rss_bytes: number;
}

export interface Units {
  source: Sid[];
  variant: Sid[];
  frontend: Sid[];
  /** Relative to the start of the build. */
  start_ns: number[];
  end_ns: number[];
  cpu_ns: number[];
  peak_rss_bytes: number[];
  gc_ns: number[];
  share_ns: number[];
  errors: boolean[];
  argv: Sid[][];
  /** The unit's compiler and options (index into option_sets); absent in older reports. */
  options?: number[];
  /** Options that describe the compile, without outputs and the like. */
  option_sets?: Sid[][];
  /** phases[p][u] */
  phases: number[][];
  /** gc_phases[p][u]: garbage collection that started in phase p; absent in older reports. */
  gc_phases?: number[][];
  /** own_phases[p][u]: gnumonic's own time in phase p; absent in older reports. */
  own_phases?: number[][];
  /** Writing gnumonic's record, after the unit's end; absent in older reports. */
  write_ns?: number[];
}

export interface Functions {
  unit: number[];
  name: Sid[];
  key: Sid[];
  group: Sid[];
  is_template: boolean[];
  file: Sid[];
  line: number[];
  passes_ns: number[];
  /** The part of it in GCC's list all_passes. */
  main_ns: number[];
  /** The front end's time in its body in this unit; absent in older reports. */
  body_ns?: number[];
}

export interface GroupBodies {
  group: Sid[];
  is_template: boolean[];
  file: Sid[];
  ns: number[];
  bodies: number[];
  /** Units with a body of it or optimizing it. */
  units: number[];
  /** The part of the front end's and optimization time in functions that several units process. */
  several_ns: number[];
  /** Of those no unit optimizes: the time in each unit (row in this). */
  by_unit: { row: number[]; unit: number[]; ns: number[] };
}

/** Self times of function bodies. */
export interface BodyTrees {
  /** Names of the kinds of bodies. */
  kinds: string[];
  /** One tree per unit and over all units (unit -1), from kinds down. */
  units: BodyRows;
  /** One tree per file, over all units, from the file down. */
  files: BodyRows;
}

/** Nodes of trees, parents before their children. */
export interface BodyRows {
  unit: number[];
  /** Row of the parent, -1 at the top. */
  parent: number[];
  /** 0 kind, 1 file, 2 function or template, 3 function, 4 what the limits left out. */
  level: number[];
  /** Index into `kinds`, a Sid (-1: no file), or for level 4 how many were left out. */
  name: number[];
  ns: number[];
  bodies: number[];
  /** Units it is in (over all units only). */
  units: number[];
}

export interface PassTree {
  /** -1 for the pass lists at the top. */
  parent: number[];
  name: Sid[];
  /** 1 for the first pass of this name under its parent, 2 for the second... */
  occurrence: number[];
}

export interface FunctionPasses {
  unit: number[];
  key: Sid[];
  node: number[];
  self_ns: number[];
  /** What the report's limit left out under a node (-1: under the function): how many, and their inclusive time. */
  omitted: { unit: number[]; key: Sid[]; parent: number[]; count: number[]; inclusive_ns: number[] };
}

export interface Passes {
  unit: number[];
  name: Sid[];
  kind: Sid[];
  count: number[];
  self_ns: number[];
}

export interface Includes {
  unit: number[];
  file: Sid[];
  /** Node index within the unit, -1 for the main file. */
  parent: number[];
  preprocess_ns: number[];
  from_project: boolean[];
}

/** Rows per file; times are summed over units. */
export interface IncludeReach {
  file: Sid[];
  /** Preprocessing the file itself. */
  own_ns: number[];
  /** With the files below it. */
  below_ns: number[];
  below_files: number[];
  /** Units whose includes lead to it. */
  units: number[];
  /** Of these, those where not all that is below it is known. */
  unknown_units: number[];
  below: {
    /** Row of the file these are below of. */
    of: number[];
    file: Sid[];
    ns: number[];
    units: number[];
    omitted: { of: number[]; count: number[]; ns: number[] };
  };
  /** The same times in each unit. */
  by_unit: { unit: number[]; file: Sid[]; own_ns: number[]; below_ns: number[] };
}

export interface Timevars {
  unit: number[];
  name: Sid[];
  /** Sid of the parent's name, -1 at the top level. */
  parent: Sid[];
  wall_ns: number[];
}

export interface IncludeCost {
  header: string;
  units_including: number;
  standalone_ns: number | null;
  peak_rss_bytes: number | null;
  error: string | null;
}
