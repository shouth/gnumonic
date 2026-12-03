// SPDX-License-Identifier: Apache-2.0
//
// Trees of measured time for the flame charts and bars: a node's width is its
// time; its children lie inside it. What a level does not attribute to
// children is left as a node of its own ("not attributed"), so that a chart
// never suggests more is known than was measured.

export type FlameKind = "root" | "phase" | "part" | "list" | "source" | "header" | "group" | "fn" | "pass" | "whole" | "unit" | "request" | "place" | "rest" | "omitted" | "gc";

export interface FlameNode {
  /** Of a tree the server builds: where it is in it. */
  id?: string;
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
  /** Of a node that stands for several left out: how many. */
  count?: number;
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

/** Places a node, and its children left to right inside it; scales them down if they overflow it. */
function place(n: FlameNode, x: number, w: number, depth: number) {
  n.x = x;
  n.w = w;
  n.depth = n.kind === "list" ? depth - 1 : depth;
  const sum = n.children.reduce((a, c) => a + c.value, 0);
  const k = sum > w && sum > 0 ? w / sum : 1;
  let cx = x;
  for (const c of n.children) {
    c.parent = n;
    // A list is no block of the chart: its items are where it would be.
    place(c, cx, c.value * k, n.kind === "list" ? depth : depth + 1);
    cx += c.value * k;
  }
}

/** Places children left to right inside their parent, from the root down. */
export function layout(root: FlameNode): FlameNode {
  place(root, 0, root.value, 0);
  return root;
}

/** Places what is below a node anew, where the node is: of children it was given after the whole was placed. */
export function layoutBelow(n: FlameNode) {
  place(n, n.x, n.w, n.kind === "list" ? n.depth + 1 : n.depth);
}

/** Sets each node's parent, below it. */
export function withParents(n: FlameNode): FlameNode {
  for (const c of n.children) {
    c.parent = n;
    withParents(c);
  }
  return n;
}
