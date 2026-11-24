// SPDX-License-Identifier: Apache-2.0
//
// The functions with the most time in a pass (including its nested passes),
// as bars under the pass's total: what the report left out, and what no
// function accounts for (IPA passes, say), as rows of their own.

import { useMemo, useState, type ReactNode } from "react";
import type { FlameNode } from "../data/flame";
import { limitNote, type Model } from "../data/model";
import { href } from "../route";
import { BarTree, type TreeState } from "./BarTree";

function make(label: string, kind: FlameNode["kind"], value: number, ref?: number): FlameNode {
  return { label, kind, value, ref, children: [], x: 0, w: 0, depth: 0 };
}

interface Props {
  m: Model;
  unit: number | null;
  /** The pass tree node, its label and its time (including nested passes). */
  node: number;
  label: string;
  total: number;
  /** What the tree does not tell of the whole, shown while nothing is selected. */
  facts: ReactNode;
}

export function PassFunctions({ m, unit, node, label, total, facts }: Props) {
  const root = useMemo(() => {
    // Not a "root": its children are ordered by time, what is left out last.
    const root = make(label, "pass", total);
    const data = m.passFunctionsOf(unit, node);
    let listed = 0;
    for (const [key, ns] of data?.rows ?? []) {
      root.children.push(make(m.str(m.fnMap.get(key)?.name ?? -1), "fn", ns, key));
      listed += ns;
    }
    if (data?.omitted) {
      const n = data.omitted.count;
      const o = make(`${n} other function${n === 1 ? "" : "s"}`, "omitted", data.omitted.ns);
      o.title = limitNote(m.view, "pass-functions", "functions under each pass, the largest first");
      root.children.push(o);
      listed += data.omitted.ns;
    }
    if (total - listed > 0) root.children.push(make("not attributed to any function", "rest", total - listed));
    root.children.forEach((c) => (c.parent = root));
    return root;
  }, [m, unit, node, label, total]);
  const [state, setState] = useState<TreeState>({ open: new Set([root]), shown: new Map() });
  const [hovered, setHovered] = useState<FlameNode | null>(null);
  const [selected, setSelected] = useState<FlameNode>(root);
  return (
    <BarTree
      root={root}
      state={state}
      onState={setState}
      selected={selected}
      onSelect={(n) => setSelected(n === selected ? root : n)}
      hovered={hovered}
      onHover={setHovered}
      reveal={null}
      facts={facts}
      linkOf={(n) => {
        const f = n.kind === "fn" && typeof n.ref === "number" ? m.fnMap.get(n.ref) : undefined;
        return f && href.fn(f.group, f.key);
      }}
    />
  );
}
