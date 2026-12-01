// SPDX-License-Identifier: Apache-2.0
//
// The embedded view data, as built by cli/src/view.rs (its schema: load.ts).
// Columns are parallel arrays; strings are indices into `strings` (-1: none).
// Some columns are coded in the data to make it smaller (cli/src/columns.rs);
// these types are of the data as read, the columns decoded (columns.ts).

export type Sid = number;

/** What every page needs, read at first. */
export interface View extends Main, FunctionPart {
  strings: string[];
}

/** The functions that some unit optimizes, by number (`key`). */
export interface FunctionPart {
  functions: Functions;
  /** Those that no unit optimizes, but whose bodies some unit processes: one row each. */
  unoptimized: { key: number[]; name: Sid[]; group: Sid[]; file: Sid[]; line: number[] };
  /** The front end's time in their bodies, over all units; functions that cannot be told apart are not here. */
  function_bodies: { key: number[]; ns: number[]; units: number[] };
  /**
   * What they were compiled to over all units: their instructions, in how many units; the copies of their bodies
   * that inlining left in others, those copies' instructions, in how many units. Of those with any.
   */
  function_code: { key: number[]; insns: number[]; units: number[]; of_inlined: number[]; inlined_copies: number[]; inlined_insns: number[]; inlined_units: number[] };
  /**
   * What inlining left of functions in others, over all units: of the instructions of `into`, those of `from`
   * (the outermost function inlined that an instruction is of), the copies, in how many units. Not all: of each
   * `into`, the largest, and those of a hundredth of its instructions or of `from`'s inlined ones.
   */
  /**
   * Groups of files by where the preprocessor found them: each searched directory that is not the system's, those
   * beside the sources, and the system's; and the group of the files of functions, templates and headers.
   */
  file_groups: { name: Sid[]; system: boolean[]; file: Sid[]; group: number[]; under: Sid[] };
  function_inlinings: { into: number[]; from: number[]; copies: number[]; insns: number[]; units: number[] };
  /** Those declared inline, also by being defined in a class or constexpr. */
  inline_functions: number[];
  /** Of each function that requests any: what it requests first, in all; the part estimated from so many samples. */
  requested: { key: number[]; ns: number[]; estimated_ns: number[]; samples: number[] };
}

/**
 * What a function requests: tree.what 13 its body, 0 an instance, 2 what is left out. An instance its lines request
 * has the line that does first in most units (and its text), and in other_lines from how many others.
 */
export interface FunctionRequests {
  /**
   * The front end's time for it with all it requests, as deep as the chains go: 13 its own body (of an instance, its
   * own time is what is not below it), 0 instances, 2 what is left out. No rows when what it requests is less than
   * 10 ms in all.
   */
  tree: RequestRows;
  /** Optimizing the same, as `tree` is: 13 optimizing it (of an instance, what is not below it). */
  back: RequestRows;
  other_lines: number[];
  /** The front end's time for it in each unit: its body and what it requests. */
  units: UnitTimes;
}

/** Each unit's part of a time, by unit: the part estimated from samples, and how many those are. */
export interface UnitTimes {
  unit: number[];
  ns: number[];
  estimated_ns: number[];
  samples: number[];
}

/** What the functions request whose numbers are a part's: number % FUNCTION_CHUNKS. */
export interface FunctionRequestChunk {
  key: number[];
  requests: FunctionRequests[];
  /** Where functions are requested from first, in each unit. */
  origin_key: number[];
  origins: OriginRows[];
}

/**
 * Where in a unit's source what requests a function first starts (GCC's "required from here"), by place: "file:line" of
 * the chunk's strings or -1 where GCC tells no file; what is written there and the function around it, or -1; the units
 * that have it so, of those that process its body or optimize it. Most units first.
 */
export interface OriginRows {
  place: number[];
  text: number[];
  function: number[];
  units: number[][];
  /** What each of those units takes for it: its body and optimizing it. */
  ns: number[][];
}

/** Where a function is requested from first, with the strings its places are of. */
export interface FunctionOrigins {
  rows: OriginRows;
  strings: string[];
}

/** What a function requests, with the strings its names are of; only of those that request at least 10 ms in all. */
export interface FunctionRequested {
  all: FunctionRequests;
  strings: string[];
}

/**
 * The parts that only some pages show, read when they do: over all units, the functions with the most time in each
 * pass; the front end of all units; and that of each header with a page (by file, a Sid), as that of a unit is.
 */
export interface OnDemand {
  /** By pass node. */
  [pass: `pass-functions-${number}`]: PassFunctionRows;
  "front-end": UnitFrontEnd;
  "header-trees": { files: Sid[]; trees: UnitFrontEnd[] };
  "request-lines": RequestLines;
  /** What lines request, in parts of 64 lines in the order of "request-lines". */
  [trees: `line-trees-${number}`]: LineTrees;
  /** What templates' instances request, by the template's name (a Sid) % 32. */
  [requests: `template-requests-${number}`]: TemplateRequestChunk;
  /** By row of `sources`. */
  [source: `source-${number}`]: SourcePart;
}

/**
 * The lines that request instances of templates first, over all units, with what that brings in: the front end's
 * time for the instances and all they request in turn (in part estimated from samples), and optimizing those that are
 * functions. Not the line's own parsing, nor what including files reads or declares; what a line of a function in it
 * (a lambda) requests is that line's, so that rows do not overlap. The largest first.
 */
export interface RequestLines {
  file: Sid[];
  line: number[];
  /** The function the line is in, or -1. */
  function: Sid[];
  /** What is written there, or -1. */
  text: Sid[];
  front_ns: number[];
  estimated_ns: number[];
  samples: number[];
  back_ns: number[];
  /** The units in which it requests any. */
  units: number[];
}

/**
 * What lines request over all units: instances (what 0; 2 what is left out), and what they request in turn, as a
 * unit's tree is below a line; the front end's and optimization's, of the same shape.
 */
export interface TemplateRequestChunk {
  name: Sid[];
  /**
   * In each unit, the instances requested by its outermost instances (one in another of the same template is it), and
   * what they request in turn; not the template's own time. Rows as a line's.
   */
  front: RequestRows[];
  back: RequestRows[];
}

export interface LineTrees {
  front: RequestRows[];
  back: RequestRows[];
}

/** The files of the project the units read, and why what is in one is not in the report ("" when it is). */
export interface Sources {
  file: Sid[];
  kept: ("" | "changed" | "not kept" | "left out")[];
}

/** What a file of the project has in it, as the build read it, and what of its lines the records tell but its front end's tree. */
export interface SourcePart {
  text: string;
  /** The bodies of the functions in it: first and last lines. */
  bodies: [number, number][];
  /** Its #include directives: the file each names (-1: not known), the units whose compilers read it there, and those where it read nothing, the file being read before. */
  includes: { line: number[]; file: Sid[]; read: number[][]; skipped: number[][] };
  /** The #include directives of other files that name it: the line, the file it is in, and the units as `includes` has them. */
  included_from: { line: number[]; file: Sid[]; read: number[][]; skipped: number[][] };
  /** The functions that are instances its lines request first, in each unit, and what each takes there: the front end in its body, and optimizing it. */
  requested: { line: number[]; unit: number[]; key: number[]; body_ns: number[]; back_ns: number[] };
}

/** What only the pages of a unit and of its functions show, read when they do. */
export interface UnitDetails {
  /** Pass times of functions, of as many functions and passes as the report keeps. */
  function_passes: FunctionPasses;
  /** For each pass node, the functions with the most time in it (inclusive); none where `function_passes` has all of them, to be made from it. */
  pass_functions?: PassFunctionRows;
  /** The front end's time in function bodies, from kinds down. */
  body_tree: BodyRows;
  /** What its front end does outside of function bodies, in C++ units with samples. */
  front_end: UnitFrontEnd | null;
}

/**
 * A unit's front end but for preprocessing, by the files it is for: the bodies
 * of the functions defined in it, the declarations in it, and what its lines
 * request.
 */
export interface UnitFrontEnd {
  /** What is left without preprocessing, function bodies, garbage collection and gnumonic's own; measured, divided by samples. */
  rest_ns: number;
  /**
   * what: 0 an instance, 2 what is left out, 4 a file (a Sid), 5 declarations,
   * 6 a line, 9 a function whose lines are not known, 10 what samples do not
   * tell of, 11 a function whose body what is below is in (-1: none), 12 the
   * files from outside of the project, below it, 13 the body of the function
   * above.
   */
  tree: RequestRows;
  /** Optimizing the functions, each where `tree` has its body, as `tree` is (no 5 or 10); 13 is optimizing the function above. */
  back: RequestRows;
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
  /** How many parts "line-trees-N" are. */
  line_tree_parts: number;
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
  /** The front end's time in function bodies. */
  body_tree: BodyTrees;
  /** The limits the report was made with, by list (null: all). */
  limits: [string, number | null][];
  includes: Includes;
  /** The includes the project's files have: edges, and each unit's edges. */
  project_graph: { from: Sid[]; to: Sid[]; to_project: boolean[]; unit: number[]; edge: number[]; read: boolean[] };
  headers: Headers;
  /** Files from outside of the project as `#include <...>` names them most: shorter than their paths. */
  spelled: { file: Sid[]; name: Sid[] };
  templates: Templates;
  timevars: Timevars;
  sources: Sources;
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
  /** The versions of GCC that made the runs, the most runs first. */
  compilers: { version: string; runs: number }[];
  wall_ns: number;
  cpus: number;
  compiler_runs: number;
  compiler_wall_ns: number;
  compiler_cpu_ns: number;
  compiler_busy_ns: number;
  average_parallelism: number;
  max_parallelism: number;
  max_concurrent_rss_bytes: number;
  /** Runs that ended with errors, records that could not be read, and what else makes the measurements less than whole. */
  failed_runs: number;
  unreadable_records: number;
  health: {
    /** Function bodies whose time could not be told, and the time of those given up. */
    untimed_bodies: number;
    untimed_ns: number;
    /** Units where the marks of passes did not match GCC's passes. */
    pass_mismatch_units: number;
    /** gnumonic's own time in its callbacks in the compiler runs (measuring slows GCC down more than that). */
    own_ns: number;
    /** Files of the project that changed after the build started. */
    changed_files: string[];
  };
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
  /** The file whose code it is, as the front end has its body: of an instance, the one that requests it first. */
  placed: Sid[];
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
  /**
   * The front end's time for the file but reading it (its functions' bodies, what it declares; not the instances of templates its lines request), summed
   * over units; the part of it estimated from samples, and how many those are. Then the same with the files below it.
   */
  front_own_ns: number[];
  front_own_estimated_ns: number[];
  front_own_samples: number[];
  front_below_ns: number[];
  front_below_estimated_ns: number[];
  front_below_samples: number[];
  /** Optimizing the functions defined in it, but templates' instances, summed over units; and with the files below it. */
  back_own_ns: number[];
  back_below_ns: number[];
  /** The same times in each unit whose includes lead to it (row in this). */
  by_unit: { row: number[]; unit: number[]; own_ns: number[]; below_ns: number[]; front_own_ns: number[]; front_below_ns: number[]; back_own_ns: number[]; back_below_ns: number[] };
}

/**
 * Templates with what they make the front end process, by that time. It is of
 * samples, and what several lead to is in the time of each.
 */
export interface Templates {
  name: Sid[];
  /** With all it requests, by what was being processed: functions, classes, matching of templates' arguments, variables. */
  front: number[][];
  /** Without what it requests. */
  own_ns: number[];
  samples: number[];
  /** Units that instantiate it or match it. */
  units: number[];
  /** What its instances are: 0 functions, 1 classes, 3 variables; 2 when it is only matched. */
  kind: number[];
  /** Where it is defined. */
  file: Sid[];
  line: number[];
  /** Distinct instances of functions, classes and variables, known exactly. */
  instances: number[];
  /** The part of the front end's time in instances that several units have. */
  several_ns: number[];
  /** Left out for having few samples, and by the limit. */
  few_samples: number;
  omitted: number;
  /** All of the front end's time with requests, and the samples that tell it. */
  all_ns: number;
  all_samples: number;
}

/** What only the page of a template shows, read when it does. */
export interface TemplateDetails {
  /** Its instances and what they request. */
  down: RequestRows;
  /** What requests it, by templates. */
  up: RequestRows;
  /** The time of its instances and what they request in each unit that has any, sampled or not. */
  units: UnitTimes;
  /**
   * Where its instances that are functions are requested from first (GCC's "required from here"), by place: "file:line"
   * of the strings or -1 where GCC tells no file; what is written there and the function around it, or -1; what the units
   * it is the place of take for those instances (their bodies and optimizing them), in how many units; those functions,
   * with that time each, and each one's units with what each takes. The most first; others left out.
   */
  origins: { place: number[]; text: number[]; function: number[]; ns: number[]; units: number[]; functions: number[][]; function_ns: number[][]; function_units: number[][][]; function_unit_ns: number[][][]; others: number; others_ns: number };
}

/** Nodes of a tree, parents before their children. */
export interface RequestRows {
  parent: number[];
  /** 0 an instance (or a template), 1 a place in the source, 2 what is left out, 3 the arguments the template is matched with. */
  what: number[];
  /** An index into the details' strings (-1: the whole), or of what is left out how many it is. */
  name: number[];
  /** Of a function some unit optimizes: its number, -1 without one. */
  key: number[];
  /** Of a line, or of a function a line is in: the line, else 0. */
  line: number[];
  /** Of a line: what is written there, as the file is now (an index into the details' strings); -1 when not known. */
  text: number[];
  ns: number[];
  /** The part of it that is estimated from samples, and how many those are. */
  estimated_ns: number[];
  samples: number[];
  /** The units that have it, where that is known exactly; -1 elsewhere. */
  units: number[];
}

/** The timevars the reports list. */
export interface Timevars {
  unit: number[];
  name: Sid[];
  wall_ns: number[];
  /** What GCC allocated in its collected heap under it. */
  ggc_bytes: number[];
}
