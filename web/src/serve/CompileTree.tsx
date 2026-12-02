// SPDX-License-Identifier: Apache-2.0
//
// The compile time of all units by phase, and in the front end and
// optimization by where in the source the code is that caused it: files,
// the functions in them and their lines, and the way from a line to what it
// requests. There is too much of it to have at once: a file's part is asked
// for when it is opened, and so is a line's.

import { useEffect, useState, type ReactNode } from "react";
import { named } from "../db/api";
import { BarTree, useTree } from "../components/BarTree";
import { Flame } from "../components/Flame";
import { layout, listedOf, node, withRest, type FlameNode } from "../data/flame";

type Phase = "front" | "back";

/** The query "compile_parts": what no file is the cause of. */
interface PartRow {
  phase: Phase;
  part: string;
  ns: number;
  units: number;
}

/** The query "caused_files". */
interface FileRow {
  file: string;
  name: string;
  project: boolean;
  nowhere: boolean;
  ns: number;
  est_ns: number;
  samples: number;
  units: number;
}

/** The query "caused_in_file". */
interface InFileRow {
  part: "itself" | "request" | "declarations";
  function: string | null;
  function_name: string | null;
  function_line: number | null;
  function_units: number;
  line: number | null;
  text: string | null;
  ns: number;
  est_ns: number;
  samples: number;
  units: number;
}

/** The query "caused_at". */
interface WayRow {
  path: string;
  parent: string | null;
  what: string;
  kind: string | null;
  name: string | null;
  arguments: string | null;
  ns: number;
  est_ns: number;
  samples: number;
  units: number;
}

const PHASES: Record<string, string> = {
  setup: "compiler start-up",
  frontend: "preprocessing, parsing, template instantiation",
  output: "assembly and debug info output",
  finish: "shutdown",
};

const OPTIMIZATION = new Set(["lowering", "ipa", "late_ipa", "optimize_codegen"]);

/** Marks a node an estimate where most of it is one. */
function estimated(n: FlameNode, est: number, samples: number): FlameNode {
  if (est * 2 > n.value) n.samples = samples;
  return n;
}

function titled(n: FlameNode, title: string): FlameNode {
  n.title = title;
  return n;
}

/** An instance by its name, with its arguments where the name leaves them out. */
function instanceName(w: WayRow): string {
  const name = w.name ?? "?";
  if (!w.arguments) return name;
  const at = name.indexOf("<...>");
  return at < 0 ? `${name}<${w.arguments}>` : `${name.slice(0, at)}<${w.arguments}>${name.slice(at + 5)}`;
}

const KINDS: Record<string, string> = {
  function: "A function template's instance",
  class: "A class template's instance",
  variable: "A variable template's instance",
  match: "Matching a template's arguments: overload resolution, partial specializations, aliases",
};

/** A way from a line, with those below it. */
interface Way {
  row: WayRow;
  n: FlameNode;
  below: Way[];
  est: number;
  samples: number;
}

/** What a line requests, over the runs, by the way to it. */
async function waysFrom(phase: Phase, file: string, line: number): Promise<FlameNode[]> {
  const rows = await named<WayRow>("caused_at", { phase, file, line });
  const kind = phase === "back" ? "fn" : "request";
  const ways = new Map<string, Way>();
  for (const row of rows) {
    const n = node(instanceName(row), kind, 0);
    n.unitCount = row.units;
    n.listOf = "instances";
    n.title = KINDS[row.kind ?? row.what];
    ways.set(row.path, { row, n, below: [], est: 0, samples: 0 });
  }
  const top: Way[] = [];
  for (const w of ways.values()) {
    const parent = w.row.parent === null ? undefined : ways.get(w.row.parent);
    (parent ? parent.below : top).push(w);
  }
  // Each one's time with what is below it; those of none left out.
  const settle = (w: Way) => {
    w.below.forEach(settle);
    const below = w.below.filter((c) => c.n.value > 0);
    w.n.children = below.map((c) => c.n);
    w.n.value = w.row.ns + below.reduce((a, c) => a + c.n.value, 0);
    w.est = w.row.est_ns + below.reduce((a, c) => a + c.est, 0);
    w.samples = w.row.samples + below.reduce((a, c) => a + c.samples, 0);
    if (below.length > 0 && w.row.ns > 0) {
      const itself = node("itself", "rest", w.row.ns);
      itself.title = phase === "back" ? "Optimizing it, without the instances it requests" : "Without what it requests";
      w.n.children.push(estimated(itself, w.row.est_ns, w.row.samples));
    }
    estimated(w.n, w.est, w.samples);
  };
  top.forEach(settle);
  return top.filter((w) => w.n.value > 0).map((w) => w.n);
}

/** What a file is the cause of in a phase: what it declares, its functions with their lines, and lines outside of functions. */
async function inFile(phase: Phase, file: string): Promise<FlameNode[]> {
  const rows = await named<InFileRow>("caused_in_file", { phase, file });
  const out: FlameNode[] = [];
  const declared = rows.filter((r) => r.part === "declarations");
  if (declared.length > 0) {
    const sum = (f: (r: InFileRow) => number) => declared.reduce((a, r) => a + f(r), 0);
    const n = node("declarations", "part", sum((r) => r.ns));
    n.title = "Parsing what the file declares and defines, outside of function bodies";
    n.unitCount = Math.max(...declared.map((r) => r.units));
    out.push(estimated(n, sum((r) => r.est_ns), sum((r) => r.samples)));
  }
  const kind = phase === "back" ? "fn" : "request";
  const byFunction = new Map<string | null, InFileRow[]>();
  for (const r of rows) {
    if (r.part === "declarations") continue;
    const list = byFunction.get(r.function) ?? [];
    list.push(r);
    byFunction.set(r.function, list);
  }
  for (const [fn, list] of byFunction) {
    const first = list[0];
    const n =
      fn === null
        ? titled(
            node("outside of functions", "part", 0),
            "In no function's body: what lines in class definitions, default arguments or at namespace scope request",
          )
        : node(first.function_name ?? "?", kind, 0);
    if (fn !== null) {
      n.gloss = first.function_line !== null ? `line ${first.function_line}` : undefined;
      n.title =
        phase === "back"
          ? "Optimizing it, and the instances its lines request first"
          : "Its body, and what its lines request: instances of templates, and what they need";
      n.listOf = "functions";
      n.unitCount = first.function_units;
    }
    let est = 0;
    let samples = 0;
    for (const r of list) {
      est += r.est_ns;
      samples += r.samples;
      n.value += r.ns;
      if (r.part === "itself") {
        const own = node(phase === "back" ? "itself" : "its body", "part", r.ns);
        own.title =
          phase === "back"
            ? "Optimizing the function itself, without the instances its lines request"
            : "Parsing the function's body, without what its lines request";
        own.unitCount = r.units;
        n.children.push(estimated(own, r.est_ns, r.samples));
      } else if (r.line !== null) {
        const line = r.line;
        const at = node(`line ${line}`, "place", r.ns);
        if (r.text !== null) {
          at.gloss = r.text.trim();
          at.glossIsCode = true;
        }
        at.title = phase === "back" ? "Optimizing what this line requests first" : "What this line requests";
        at.listOf = "lines";
        at.unitCount = r.units;
        at.load = () =>
          waysFrom(phase, file, line).then((ways) => {
            const covered = ways.reduce((a, c) => a + c.value, 0);
            if (ways.length > 0 && at.value - covered > 0) {
              const rest = node("itself", "rest", at.value - covered);
              rest.title = "The line's own, without what it requests";
              ways.push(rest);
            }
            return ways;
          });
        n.children.push(estimated(at, r.est_ns, r.samples));
      }
    }
    estimated(n, est, samples);
    listedOf(n);
    out.push(withRest(n, "itself", phase === "back" ? "Optimizing it, without the instances it requests" : "Without what it requests"));
  }
  return out;
}

/** A file of the source as the cause of time in a phase; what it is the cause of comes when it is opened. */
function fileNode(phase: Phase, f: FileRow): FlameNode {
  const n = f.nowhere ? node("no place in the source", "part", f.ns) : node(f.name, "header", f.ns);
  if (f.nowhere) n.title = "Where GCC tells no place: what it does at the end of the unit, say";
  else {
    n.name = f.name;
    n.title =
      phase === "back"
        ? "Optimizing the functions whose bodies the front end has here: those defined in it, and the instances its lines request first"
        : "What is done for this file, but reading it: its functions' bodies, what it declares, and what its lines request";
  }
  n.unitCount = f.units;
  n.listOf = "files of the project";
  n.load = () => inFile(phase, f.file);
  return estimated(n, f.est_ns, f.samples);
}

/** The files a phase's time is caused in: those of the project one by one, the others together. */
function files(phase: Phase, rows: FileRow[]): FlameNode[] {
  const out = rows.filter((f) => f.project || f.nowhere).map((f) => fileNode(phase, f));
  const outside = rows.filter((f) => !f.project && !f.nowhere);
  if (outside.length > 0) {
    const sum = (g: (f: FileRow) => number) => outside.reduce((a, f) => a + g(f), 0);
    const list = node("files from outside", "list", sum((f) => f.ns), undefined, outside.map((f) => fileNode(phase, f)));
    list.title =
      phase === "back"
        ? "Files from outside of the project, like the standard library's: optimizing the functions whose bodies the front end has there"
        : "Files from outside of the project, like the standard library's: what is done for them but reading them";
    out.push(estimated(list, sum((f) => f.est_ns), sum((f) => f.samples)));
  }
  return out;
}

function partNode(p: PartRow): FlameNode {
  const kind = p.part === "garbage collection" || p.part === "gnumonic" ? "gc" : p.part === "not divided" ? "rest" : p.part === "passes on whole units" ? "whole" : "part";
  const n = node(p.part, kind, p.ns);
  n.unitCount = p.units;
  n.title = PART_TITLES[p.part];
  return n;
}

const PART_TITLES: Record<string, string> = {
  "garbage collection": "GCC's garbage collection while in this phase; it belongs to no pass, function or header",
  gnumonic:
    "gnumonic's work in its callbacks while measuring; it is in no other block. Measuring slows GCC down more than this, " +
    "a tenth or so of a compile in all (GCC's timers it turns on, sampling, GCC calling it after every pass), which is in the other blocks",
  "not divided": "What is left of the front end without preprocessing and function bodies; no samples tell what it is",
  "passes on whole units": "Time in passes that work on a unit as a whole, like interprocedural analysis, not on one function",
  "project headers": "Files under the project's directory, without the files they include",
  "headers from outside": "Files outside the project's directory, like the standard library's, without the files they include",
};

function frontEnd(ns: number, parts: PartRow[], rows: FileRow[]): FlameNode {
  const front = node("front end", "phase", ns, "frontend");
  front.title = PHASES.frontend;
  const read = parts.filter((p) => p.part === "project headers" || p.part === "headers from outside");
  if (read.length > 0) {
    const pre = node("preprocessing", "part", read.reduce((a, p) => a + p.ns, 0), "preprocessing", read.map(partNode));
    pre.title = "Reading the included files: preprocessing and lexing (in C, also parsing them)";
    front.children.push(pre);
  }
  front.children.push(...files("front", rows));
  front.children.push(...parts.filter((p) => p.part === "garbage collection" || p.part === "gnumonic" || p.part === "not divided").map(partNode));
  listedOf(front);
  return withRest(front, "not attributed", "What is not told apart");
}

function optimization(ns: number, parts: PartRow[], rows: FileRow[]): FlameNode {
  const back = node("optimization and code generation", "phase", ns, "backend");
  back.title = "lowering, interprocedural analysis, optimization and code generation";
  back.children.push(...files("back", rows), ...parts.map(partNode));
  listedOf(back);
  return withRest(back, "outside any pass", "Time in these phases that no pass accounts for");
}

/** The tree of all units' compile time, its first levels. */
function compileTree(total: number, phases: { phase: string; ns: number }[], parts: PartRow[], front: FileRow[], back: FileRow[]): FlameNode {
  const out: FlameNode[] = [];
  const backNs = phases.filter((p) => OPTIMIZATION.has(p.phase)).reduce((a, p) => a + p.ns, 0);
  let backDone = false;
  for (const p of phases) {
    if (OPTIMIZATION.has(p.phase)) {
      if (!backDone) out.push(optimization(backNs, parts.filter((q) => q.phase === "back"), back));
      backDone = true;
    } else if (p.phase === "frontend") {
      out.push(frontEnd(p.ns, parts.filter((q) => q.phase === "front"), front));
    } else {
      const n = node(p.phase, "phase", p.ns, p.phase);
      n.title = PHASES[p.phase];
      out.push(n);
    }
  }
  const root = node("all units", "root", total, undefined, out.filter((n) => n.value > 0));
  root.inOrder = true;
  return layout(root);
}

const frontAndBack = (n: FlameNode) => n.ref === "frontend" || n.ref === "backend";

/** The compile time of all units, as a flame chart and bars. */
export function CompileTree({ total, phases, facts }: { total: number; phases: { phase: string; ns: number }[]; facts: ReactNode }) {
  const [root, setRoot] = useState<FlameNode | null>(null);
  useEffect(() => {
    Promise.all([named<PartRow>("compile_parts"), named<FileRow>("caused_files", { phase: "front" }), named<FileRow>("caused_files", { phase: "back" })]).then(
      ([parts, front, back]) => setRoot(compileTree(total, phases, parts, front, back)),
      () => setRoot(null),
    );
  }, [total, phases]);
  if (!root) return <div className="splash loading muted">Loading…</div>;
  return <Tree root={root} facts={facts} />;
}

function Tree({ root, facts }: { root: FlameNode; facts: ReactNode }) {
  const tree = useTree(root, frontAndBack);
  return (
    <div className="time-tree">
      <Flame root={root} selected={tree.selected} onSelect={(n) => tree.select(n, "chart")} hovered={tree.hovered} onHover={tree.hover} version={tree.version} />
      <BarTree tree={tree} linkOf={() => undefined} facts={facts} />
    </div>
  );
}
