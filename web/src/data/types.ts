// SPDX-License-Identifier: Apache-2.0
//
// The embedded view data (gnumonic.view/6), as built by cli/src/view.rs.
// Columns are parallel arrays; strings are indices into `strings` (-1: none).

export type Sid = number;

/** What every page needs, read at first. */
export interface View extends Main, FunctionPart {
  strings: string[];
}

/** The functions that some unit optimizes, by number (`key`). */
export interface FunctionPart {
  functions: Functions;
  /** The front end's time in their bodies, over all units; functions that cannot be told apart are not here. */
  function_bodies: { key: number[]; ns: number[]; units: number[] };
  /** Those declared inline, also by being defined in a class or constexpr. */
  inline_functions: number[];
}

/** What only the pages of a unit and of its functions show, read when they do. */
export interface UnitDetails {
  /** Pass times of functions, of as many functions and passes as the report keeps. */
  function_passes: FunctionPasses;
  /** For each pass node, the functions with the most time in it (inclusive). */
  pass_functions: PassFunctionRows;
  /** The front end's time in function bodies, from kinds down. */
  body_tree: BodyRows;
}

/** For each pass node, the functions with the most time in it (inclusive). */
export interface PassFunctionRows {
  node: number[];
  key: number[];
  ns: number[];
  omitted: { node: number[]; count: number[]; ns: number[] };
}

export interface Main {
  schema: string;
  /** How many parts the strings are in. */
  string_parts: number;
  build: Build;
  /** In the order of `units.phases` rows. */
  phases: Phase[];
  units: Units;
  /** Runs that the report is not of; times are relative to the start of the build. */
  others: { source: Sid[]; start_ns: number[]; end_ns: number[] };
  /** Every function and template. */
  groups: Groups;
  /** GCC's pass pipeline, one node per pass instance. */
  pass_tree: PassTree;
  /** Each unit's passes on the tree: self time and runs of each node. */
  unit_passes: {
    unit: number[];
    node: number[];
    self_ns: number[];
    /** The part of it on the unit as a whole, not on a function. */
    whole_ns: number[];
    count: number[];
  };
  /** Over all units. */
  pass_functions: PassFunctionRows;
  /** The front end's time in function bodies. */
  body_tree: BodyTrees;
  /** The limits the report was made with, by list (null: all). */
  limits: [string, number | null][];
  includes: Includes;
  /** The includes the project's files have: edges, and each unit's edges. */
  project_graph: { from: Sid[]; to: Sid[]; to_project: boolean[]; unit: number[]; edge: number[]; read: boolean[] };
  headers: Headers;
  timevars: Timevars;
}

export interface Phase {
  name: string;
  description: string;
  /** Whether passes run in it. */
  optimization: boolean;
}

export interface Build {
  command: string[];
  exit: { code: number } | { signal: number } | null;
  project_root: string;
  ccache: boolean;
  /** Units with timevars that gnumonic does not understand. */
  unread_timevars: number;
  /** What the report is of, when not of the whole build. */
  scope: { paths: string[]; exclude: string[] } | null;
  /** Runs that are in here for the precompiled headers they make. */
  precompiled: number;
  /** Runs that are not in here: of sources not in the scope, and configure checks. */
  others: { runs: number; wall_ns: number };
  checks: { runs: number; wall_ns: number };
  unmeasured: { version: string; target: string; reason: string }[];
  wall_ns: number;
  cpus: number;
  compiler_runs: number;
  compiler_wall_ns: number;
  compiler_cpu_ns: number;
  compiler_busy_ns: number;
  average_parallelism: number;
  max_parallelism: number;
  max_concurrent_rss_bytes: number;
}

export interface Units {
  source: Sid[];
  variant: Sid[];
  /** Relative to the start of the build. */
  start_ns: number[];
  end_ns: number[];
  cpu_ns: number[];
  peak_rss_bytes: number[];
  share_ns: number[];
  errors: boolean[];
  argv: Sid[][];
  /** The unit's compiler and options (index into option_sets). */
  options: number[];
  /** Options that describe the compile, without outputs and the like. */
  option_sets: Sid[][];
  /** phases[p][u] */
  phases: number[][];
  /** gc_phases[p][u]: garbage collection that started in phase p. */
  gc_phases: number[][];
  /** own_phases[p][u]: gnumonic's own time in phase p. */
  own_phases: number[][];
  /** Writing gnumonic's record, after the unit's end. */
  write_ns: number[];
}

export interface Functions {
  unit: number[];
  name: Sid[];
  /** The same function across units. */
  key: number[];
  group: Sid[];
  file: Sid[];
  line: number[];
  passes_ns: number[];
  /** The part of it in GCC's list all_passes. */
  main_ns: number[];
  /** The front end's time in its body in this unit. */
  body_ns: number[];
}

export interface Groups {
  group: Sid[];
  is_template: boolean[];
  file: Sid[];
  /** The front end's time in the bodies of its functions (not in a template's definition) over all units. */
  front_end_ns: number[];
  /** Units with a body of it or optimizing it. */
  units: number[];
  /** The part of the front end's and optimization time in functions that several units process. */
  several_ns: number[];
  /** Of those no unit optimizes: the front end's time in each unit (row in this). */
  by_unit: { row: number[]; unit: number[]; ns: number[] };
}

/** Self times of function bodies. */
export interface BodyTrees {
  /** Names of the kinds of bodies. */
  kinds: string[];
  /** Over all units, from kinds down. */
  all: BodyRows;
  /** One tree per file, over all units, from the file down. */
  files: BodyRows;
}

/** Nodes of trees, parents before their children. */
export interface BodyRows {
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
  key: number[];
  node: number[];
  self_ns: number[];
  /** What the report's limit left out under a node (-1: under the function): how many, and their inclusive time. */
  omitted: { key: number[]; parent: number[]; count: number[]; inclusive_ns: number[] };
}

export interface Includes {
  unit: number[];
  file: Sid[];
  /** Node index within the unit, -1 for the main file. */
  parent: number[];
  preprocess_ns: number[];
  /** A file of the project. */
  project: boolean[];
}

/** Included files, with what is below each along all #include directives; times are summed over units. */
export interface Headers {
  file: Sid[];
  bytes: (number | null)[];
  /** The source of a unit that another one includes, not a header. */
  source: boolean[];
  /** Included by a unit's source or by a header of the project. */
  from_project: boolean[];
  /** Preprocessing the file itself. */
  own_ns: number[];
  /** With the files below it. */
  below_ns: number[];
  /** Files below it, in any unit. */
  below_files: number[];
  /** The same times in each unit whose includes lead to it (row in this). */
  by_unit: { row: number[]; unit: number[]; own_ns: number[]; below_ns: number[] };
}

/** The timevars the reports list. */
export interface Timevars {
  unit: number[];
  name: Sid[];
  wall_ns: number[];
}
