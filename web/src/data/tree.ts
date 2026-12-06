// SPDX-License-Identifier: Apache-2.0
//
// A tree the server builds (cli/src/db/flame.rs) as flame nodes: what is
// below a node that was not answered with it is asked for when it is opened;
// a report in one file has only what it keeps.

import { served, tree, type TreeAnswer, type TreeName, type TreeRow } from "../db/api";
import { node, PASS_GLOSS, type FlameKind, type FlameNode } from "./flame";

function linkOf(r: TreeRow, unit: string): string | undefined {
  const units = unit ? `/units/${unit}` : "";
  if ((r.what === "function_parse" || r.what === "function_optimization") && r.function) return `#/functions/${r.function}`;
  if (r.kind === "header" && r.file) return `#/headers/${r.file}`;
  // A line: what it requests. A report in one file has no pages of lines.
  if (r.kind === "place" && r.file && r.line !== null && served()) return `#/requests/${r.file}/${r.line}`;
  if (r.template) return `#/templates/${r.template}`;
  if (r.kind === "pass" && r.pass) return `#/passes/${r.pass}${units}`;
  return undefined;
}

function flameNode(r: TreeRow, what: Record<string, string>, unit: string): FlameNode {
  const n = node(r.label, r.kind as FlameKind, r.ns, r.kind === "phase" ? r.label : undefined);
  n.id = r.id;
  if (r.kind !== "root") n.title = what[r.what];
  n.link = linkOf(r, unit);
  n.gloss = r.gloss ?? (r.kind === "pass" ? PASS_GLOSS[r.label] : undefined);
  if (r.code) n.glossIsCode = true;
  if (r.name !== null) n.name = r.name;
  // An estimate where most of it is one.
  if (r.est_ns * 2 > r.ns) n.samples = r.samples;
  if (!unit && r.units !== null) n.unitCount = r.units;
  if (r.in_order) n.inOrder = true;
  if (r.count !== null) n.count = r.count;
  return n;
}

/** Of a tree of requests, the time of one phase: 0 where it has none. */
export function phaseTime(root: FlameNode, phase: "parsing" | "optimization"): number {
  return root.children.find((c) => c.kind === "phase" && c.ref === phase)?.value ?? 0;
}

/** The node an answer is below, with what was answered below it; null for none. */
export function treeOf(a: TreeAnswer, unit: string, name: TreeName = "compile"): FlameNode | null {
  const byId = new Map<string, FlameNode>();
  let start: FlameNode | null = null;
  for (const r of a.nodes) {
    const n = flameNode(r, a.what, unit);
    byId.set(r.id, n);
    const parent = r.parent === null ? undefined : byId.get(r.parent);
    if (parent) parent.children.push(n);
    else start ??= n;
  }
  // What is below a node but not answered: asked for when it is opened, where there is a server to ask.
  if (served()) {
    for (const r of a.nodes) {
      const n = byId.get(r.id)!;
      if (r.more) n.load = () => below(name, n, r.id, unit);
    }
  } else {
    for (const n of byId.values()) {
      if (n.kind === "omitted") n.title = "This report keeps the largest of each kind; gnumonic serve shows all of it";
    }
  }
  return start;
}

/** All that is right below a node: those it has kept as they are, with what is below them. */
async function below(name: TreeName, n: FlameNode, id: string, unit: string): Promise<FlameNode[]> {
  const fresh = treeOf(await tree(name, { unit, below: id, depth: 1 }), unit, name);
  const had = new Map(n.children.map((c) => [c.id, c]));
  return (fresh?.children ?? []).map((c) => had.get(c.id) ?? c);
}
