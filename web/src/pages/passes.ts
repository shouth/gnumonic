// SPDX-License-Identifier: Apache-2.0
//
// Passes as tree blocks: those with time, under the passes they are in, each
// with its own time and that of the passes in it.

import { named } from "../db/api";
import { node, PASS_GLOSS, type FlameNode } from "../data/flame";

export interface PassRow {
  pass: string;
  parent: string | null;
  name: string;
}

/** The passes of `own` (pass, its own time) in GCC's pipeline, the largest first. */
export async function passBlocks(own: { pass: string; ns: number }[], run = ""): Promise<FlameNode[]> {
  return (await blocksOf(own, run)).top;
}

/** The block of a pass, with the passes nested in it, of `own`; null where it has no time. */
export async function passSubtree(own: { pass: string; ns: number }[], pass: string, run = ""): Promise<FlameNode | null> {
  const b = (await blocksOf(own, run)).blocks.get(pass);
  return b && b.value > 0 ? b : null;
}

async function blocksOf(own: { pass: string; ns: number }[], run: string): Promise<{ top: FlameNode[]; blocks: Map<string, FlameNode> }> {
  const pipeline = await named<PassRow>("pass_tree");
  const of = new Map(pipeline.map((p) => [p.pass, p]));
  const self = new Map(own.filter((p) => p.ns > 0).map((p) => [p.pass, p.ns]));
  const blocks = new Map<string, FlameNode>();
  const top: FlameNode[] = [];
  const get = (pass: string): FlameNode => {
    let b = blocks.get(pass);
    if (!b) {
      const p = of.get(pass);
      b = node(p?.name ?? "?", "pass", 0);
      b.gloss = p ? PASS_GLOSS[p.name] : undefined;
      b.link = run ? `#/passes/${pass}/units/${run}` : `#/passes/${pass}`;
      blocks.set(pass, b);
      const parent = p?.parent ?? null;
      (parent !== null && of.has(parent) ? get(parent).children : top).push(b);
    }
    return b;
  };
  for (const pass of self.keys()) get(pass);
  const settle = (pass: string, b: FlameNode): number => {
    const mine = self.get(pass) ?? 0;
    const nested = b.children.reduce((a, c) => a + settle(keyOf.get(c)!, c), 0);
    if (b.children.length > 0 && mine > 0) {
      const itself = node("itself", "rest", mine);
      itself.title = "The pass's own time, without the passes in it";
      b.children.push(itself);
    }
    b.value = mine + nested;
    b.children.sort((x, y) => y.value - x.value);
    return b.value;
  };
  const keyOf = new Map([...blocks].map(([k, b]) => [b, k]));
  top.forEach((b) => settle(keyOf.get(b)!, b));
  return { top: top.sort((x, y) => y.value - x.value), blocks };
}

/** The passes' time on whole units, of a run or all (''). */
export async function wholePasses(run: string): Promise<FlameNode[]> {
  return passBlocks(await named<{ pass: string; ns: number }>("whole_passes", { run }), run);
}

/** The passes' time on a function, in a run or all (''). */
export async function functionPasses(run: string, fn: string): Promise<FlameNode[]> {
  return passBlocks(await named<{ pass: string; ns: number }>("function_passes", { run, function: fn }), run);
}
