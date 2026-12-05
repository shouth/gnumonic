// SPDX-License-Identifier: Apache-2.0
//
// The compile time of all units by phase, and in the front end and
// optimization by where in the source the code is that caused it: files,
// the functions in them and their lines, and the way from a line to what it
// requests. The server builds the tree (cli/src/db/flame.rs): what the
// chart shows comes at once, and what is below a smaller node when it is
// opened.

import type { ReactNode } from "react";
import { tree, type TreeName } from "../db/api";
import { BarTree, useTree } from "../components/BarTree";
import { Flame } from "../components/Flame";
import { layout, node, type FlameNode } from "../data/flame";
import { treeOf } from "../data/tree";
import { useAnswer } from "./hooks";

/** What the chart shows at once: what is at least this part of the whole. */
const SHOWN = 0.002;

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

const frontAndBack = (n: FlameNode) => n.ref === "frontend" || n.ref === "backend";

/**
 * A tree the server builds, below a node, with what the chart shows of it: undefined till it comes, null for none. The
 * tree is kept: going back to it, it has what was asked for below its rows too.
 */
export function useBuiltTree(name: TreeName, unit: string, below: string): FlameNode | null | undefined {
  return useAnswer(`built ${name} ${unit} ${below}`, () =>
    tree(name, { unit, below, least: SHOWN }).then((a) => {
      const r = treeOf(a, unit, name);
      return r && layout(r);
    }),
  );
}

/** The compile time of all units (unit ''), or of one unit, as a flame chart and bars. */
export function CompileTree({ unit = "", facts }: { unit?: string; facts: ReactNode }) {
  const root = useBuiltTree("compile", unit, "");
  if (root === undefined) return <div className="splash loading muted">Loading…</div>;
  if (root === null) return null;
  return <Tree root={root} facts={facts} fill={false} />;
}

/** A tree as a flame chart and bars; rows lead where their `link` is. */
export function Tree({ root, facts, initiallyOpen = frontAndBack, fill = true }: { root: FlameNode; facts: ReactNode; initiallyOpen?: (n: FlameNode) => boolean; fill?: boolean }) {
  // What is wide enough to see in the chart, there from the first (where the server has not built it so).
  const tree = useTree(root, initiallyOpen, fill ? SHOWN : undefined);
  return (
    <div className="time-tree">
      <Flame root={root} selected={tree.selected} onSelect={(n) => tree.select(n, "chart")} hovered={tree.hovered} onHover={tree.hover} version={tree.version} />
      <BarTree tree={tree} linkOf={(n) => n.link} facts={facts} />
    </div>
  );
}

/**
 * What the code of a file is the cause of, over the report's units: the front end's time for it but reading it, and
 * optimizing the functions whose bodies the front end has there.
 */
export function FileTree({ file, label, facts }: { file: string; label: string; facts: (root: FlameNode) => ReactNode }) {
  // The file's node in a phase, as the phase's: what is below it comes with it.
  const phase = (p: "front" | "back", name: string, ref: string, title: string) =>
    tree("compile", { unit: "", below: `${p}/file:${file}`, least: SHOWN }).then((a): FlameNode | null => {
      const n = treeOf(a, "");
      if (!n) return null;
      Object.assign(n, { label: name, kind: "phase", ref, title, link: undefined, name: undefined, unitCount: undefined });
      return n;
    });
  const root = useAnswer(`file tree ${file} ${label}`, () =>
    Promise.all([phase("front", "front end", "frontend", "The front end's time in the bodies"), phase("back", "optimization", "backend", "The time of the optimization passes")]).then((phases) => {
      const kids = phases.filter((n): n is FlameNode => n !== null && n.value > 0);
      if (kids.length === 0) return null;
      const r = node(label, "root", kids.reduce((a, c) => a + c.value, 0), undefined, kids);
      r.inOrder = true;
      return layout(r);
    }),
  );
  if (root === undefined) return <div className="splash loading muted">Loading…</div>;
  if (root === null) return null;
  return <Tree root={root} facts={facts(root)} fill={false} />;
}
