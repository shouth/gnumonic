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
import { functionPasses, wholePasses } from "./passes";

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
  file: string | null;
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
  template: string | null;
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
export function instanceName(w: { name: string | null; arguments: string | null }): string {
  const name = w.name ?? "?";
  if (!w.arguments) return name;
  const at = name.indexOf("<...>");
  return at < 0 ? `${name}<${w.arguments}>` : `${name.slice(0, at)}<${w.arguments}>${name.slice(at + 5)}`;
}

export const KINDS: Record<string, string> = {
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
async function waysFrom(run: string, phase: Phase, file: string, line: number): Promise<FlameNode[]> {
  const rows = await named<WayRow>("caused_at", { phase, file, line, run });
  const kind = phase === "back" ? "fn" : "request";
  const ways = new Map<string, Way>();
  for (const row of rows) {
    const n = row.kind === "others" ? node(row.name ?? "others", "omitted", 0) : node(instanceName(row), kind, 0);
    n.unitCount = run ? undefined : row.units;
    n.listOf = "instances";
    n.title = KINDS[row.kind ?? row.what];
    if (row.template) n.link = `#/templates/${row.template}`;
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
async function inFile(run: string, phase: Phase, file: string): Promise<FlameNode[]> {
  const rows = await named<InFileRow>("caused_in_file", { phase, file, run });
  const out: FlameNode[] = [];
  const declared = rows.filter((r) => r.part === "declarations");
  if (declared.length > 0) {
    const sum = (f: (r: InFileRow) => number) => declared.reduce((a, r) => a + f(r), 0);
    const n = node("declarations", "part", sum((r) => r.ns));
    n.title = "Parsing what the file declares and defines, outside of function bodies";
    n.unitCount = run ? undefined : Math.max(...declared.map((r) => r.units));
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
    n.unitCount = run ? undefined : first.function_units;
    if (fn !== null) {
      n.gloss = first.function_line !== null ? `line ${first.function_line}` : undefined;
      n.title =
        phase === "back"
          ? "Optimizing it, and the instances its lines request first"
          : "Its body, and what its lines request: instances of templates, and what they need";
      n.listOf = "functions";
      n.link = `#/functions/${fn}`;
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
        own.unitCount = run ? undefined : r.units;
        if (phase === "back" && fn !== null) own.load = () => functionPasses(run, fn);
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
        at.link = `#/sources/${file}${run ? `/units/${run}` : ""}?line=${line}`;
        at.unitCount = run ? undefined : r.units;
        at.load = () =>
          waysFrom(run, phase, file, line).then((ways) => {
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

interface IncludeRow {
  node: number;
  parent: number | null;
  file: string;
  name: string;
  project: boolean;
  incl_ns: number;
}

/** What a run read by #include, in the order it read the files; the reads of a file by the same one together. */
async function includeTree(run: string): Promise<FlameNode[]> {
  const rows = await named<IncludeRow>("include_tree", { run });
  const top: FlameNode[] = [];
  const index = new Map<FlameNode | null, Map<string, FlameNode>>();
  const placed = new Map<number, FlameNode>();
  for (const r of rows) {
    const parent = r.parent === null ? null : placed.get(r.parent) ?? null;
    let byFile = index.get(parent);
    if (!byFile) index.set(parent, (byFile = new Map()));
    let n = byFile.get(r.file);
    if (!n) {
      n = node(r.name, "header", 0);
      n.name = r.name;
      if (r.project) n.link = `#/headers/${r.file}`;
      byFile.set(r.file, n);
      (parent ? parent.children : top).push(n);
    }
    n.value += r.incl_ns;
    placed.set(r.node, n);
  }
  return top;
}

/** A file of the source as the cause of time in a phase; what it is the cause of comes when it is opened. */
function fileNode(run: string, phase: Phase, f: FileRow): FlameNode {
  const n = f.nowhere ? node("no place in the source", "part", f.ns) : node(f.name, "header", f.ns);
  if (f.nowhere) n.title = "Where GCC tells no place: what it does at the end of the unit, say";
  else {
    n.name = f.name;
    n.link = `#/headers/${f.file}`;
    n.title =
      phase === "back"
        ? "Optimizing the functions whose bodies the front end has here: those defined in it, and the instances its lines request first"
        : "What is done for this file, but reading it: its functions' bodies, what it declares, and what its lines request";
  }
  n.unitCount = run ? undefined : f.units;
  n.listOf = "files of the project";
  if (!f.nowhere && f.file !== null) n.load = () => inFile(run, phase, f.file!);
  return estimated(n, f.est_ns, f.samples);
}

/** The files a phase's time is caused in: those of the project one by one, the others together. */
function files(run: string, phase: Phase, rows: FileRow[]): FlameNode[] {
  const out = rows.filter((f) => f.project || f.nowhere).map((f) => fileNode(run, phase, f));
  const outside = rows.filter((f) => !f.project && !f.nowhere);
  if (outside.length > 0) {
    const sum = (g: (f: FileRow) => number) => outside.reduce((a, f) => a + g(f), 0);
    const list = node("files from outside", "list", sum((f) => f.ns), undefined, outside.map((f) => fileNode(run, phase, f)));
    list.title =
      phase === "back"
        ? "Files from outside of the project, like the standard library's: optimizing the functions whose bodies the front end has there"
        : "Files from outside of the project, like the standard library's: what is done for them but reading them";
    out.push(estimated(list, sum((f) => f.est_ns), sum((f) => f.samples)));
  }
  return out;
}

function partNode(run: string, p: PartRow): FlameNode {
  const kind = p.part === "garbage collection" || p.part === "gnumonic" ? "gc" : p.part === "not divided" ? "rest" : p.part === "passes on whole units" ? "whole" : "part";
  const n = node(p.part, kind, p.ns);
  n.unitCount = run ? undefined : p.units;
  n.title = PART_TITLES[p.part];
  if (kind === "whole") n.load = () => wholePasses(run);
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

function frontEnd(run: string, ns: number, parts: PartRow[], rows: FileRow[]): FlameNode {
  const front = node("front end", "phase", ns, "frontend");
  front.title = PHASES.frontend;
  const read = parts.filter((p) => p.part === "project headers" || p.part === "headers from outside");
  if (read.length > 0) {
    const pre = node("preprocessing", "part", read.reduce((a, p) => a + p.ns, 0), "preprocessing", run ? [] : read.map((p) => partNode(run, p)));
    pre.title = "Reading the included files: preprocessing and lexing (in C, also parsing them)";
    if (run) pre.load = () => includeTree(run);
    front.children.push(pre);
  }
  const byFile = files(run, "front", rows);
  front.children.push(...byFile);
  front.children.push(...parts.filter((p) => p.ns > 0 && (p.part === "garbage collection" || p.part === "gnumonic" || p.part === "not divided")).map((p) => partNode(run, p)));
  // What rounding the samples' parts loses goes to the largest file of the project.
  const left = front.value - front.children.reduce((a, c) => a + c.value, 0);
  const largest = byFile.filter((c) => c.kind === "header").reduce((a: FlameNode | undefined, c) => (!a || c.value > a.value ? c : a), undefined);
  if (largest && Math.abs(left) * 1000 < front.value) largest.value += left;
  listedOf(front);
  return withRest(front, "not attributed", "What is not told apart");
}

function optimization(run: string, ns: number, parts: PartRow[], rows: FileRow[]): FlameNode {
  const back = node("optimization and code generation", "phase", ns, "backend");
  back.title = "lowering, interprocedural analysis, optimization and code generation";
  back.children.push(...files(run, "back", rows), ...parts.filter((p) => p.ns > 0).map((p) => partNode(run, p)));
  listedOf(back);
  return withRest(back, "outside any pass", "Time in these phases that no pass accounts for");
}

/** The tree of all units' compile time, its first levels. */
function compileTree(run: string, label: string, total: number, phases: { phase: string; ns: number }[], parts: PartRow[], front: FileRow[], back: FileRow[]): FlameNode {
  const out: FlameNode[] = [];
  const backNs = phases.filter((p) => OPTIMIZATION.has(p.phase)).reduce((a, p) => a + p.ns, 0);
  let backDone = false;
  for (const p of phases) {
    if (OPTIMIZATION.has(p.phase)) {
      if (!backDone) out.push(optimization(run, backNs, parts.filter((q) => q.phase === "back"), back));
      backDone = true;
    } else if (p.phase === "frontend") {
      out.push(frontEnd(run, p.ns, parts.filter((q) => q.phase === "front"), front));
    } else {
      const n = node(p.phase, "phase", p.ns, p.phase);
      n.title = PHASES[p.phase];
      out.push(n);
    }
  }
  const root = node(label, "root", total, undefined, out.filter((n) => n.value > 0));
  root.inOrder = true;
  return layout(root);
}

const frontAndBack = (n: FlameNode) => n.ref === "frontend" || n.ref === "backend";

/** The compile time of all units (run ''), or of one run, as a flame chart and bars. */
export function CompileTree({ run = "", label = "all units", total, phases, facts }: { run?: string; label?: string; total: number; phases: { phase: string; ns: number }[]; facts: ReactNode }) {
  const [root, setRoot] = useState<FlameNode | null>(null);
  useEffect(() => {
    Promise.all([named<PartRow>("compile_parts", { run }), named<FileRow>("caused_files", { phase: "front", run }), named<FileRow>("caused_files", { phase: "back", run })]).then(
      ([parts, front, back]) => setRoot(compileTree(run, label, total, phases, parts, front, back)),
      () => setRoot(null),
    );
  }, [run, label, total, phases]);
  if (!root) return <div className="splash loading muted">Loading…</div>;
  return <Tree root={root} facts={facts} />;
}

/** A tree as a flame chart and bars; rows lead where their `link` is. */
export function Tree({ root, facts, initiallyOpen = frontAndBack }: { root: FlameNode; facts: ReactNode; initiallyOpen?: (n: FlameNode) => boolean }) {
  // What is wide enough to see in the chart, there from the first.
  const tree = useTree(root, initiallyOpen, 0.002);
  return (
    <div className="time-tree">
      <Flame root={root} selected={tree.selected} onSelect={(n) => tree.select(n, "chart")} hovered={tree.hovered} onHover={tree.hover} version={tree.version} />
      <BarTree tree={tree} linkOf={(n) => n.link} facts={facts} />
    </div>
  );
}

/**
 * What the code of a file is the cause of, over the report's runs: the front end's time for it but reading it, and
 * optimizing the functions whose bodies the front end has there.
 */
export function FileTree({ file, label, facts }: { file: string; label: string; facts: (root: FlameNode) => ReactNode }) {
  const [root, setRoot] = useState<FlameNode | null | undefined>(undefined);
  useEffect(() => {
    Promise.all([inFile("", "front", file), inFile("", "back", file)]).then(
      ([front, back]) => {
        const phase = (name: string, ref: string, children: FlameNode[], title: string) => {
          const n = node(name, "phase", children.reduce((a, c) => a + c.value, 0), ref, children);
          n.title = title;
          listedOf(n);
          return n;
        };
        const kids = [
          phase("front end", "frontend", front, "The front end's time in the bodies"),
          phase("optimization", "backend", back, "The time of the optimization passes"),
        ].filter((n) => n.value > 0);
        if (kids.length === 0) return setRoot(null);
        const r = node(label, "root", kids.reduce((a, c) => a + c.value, 0), undefined, kids);
        r.inOrder = true;
        setRoot(layout(r));
      },
      () => setRoot(null),
    );
  }, [file, label]);
  if (root === undefined) return <div className="splash loading muted">Loading…</div>;
  if (root === null) return null;
  return <Tree root={root} facts={facts(root)} />;
}
