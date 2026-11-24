// SPDX-License-Identifier: Apache-2.0
//
// The tree of measured time: a flame chart for its shape and bars for its
// numbers, sharing one selection. Selecting a block in the chart opens the
// bars down to it; hovering a block or a row shows it in both.

import { useState, type ReactNode } from "react";
import type { FlameNode } from "../data/flame";
import type { Model } from "../data/model";
import { href } from "../route";
import { BarTree, STEP, orderedChildren, type TreeState } from "./BarTree";
import { Flame } from "./Flame";

interface Props {
  m: Model;
  root: FlameNode;
  /** The unit the tree is of (null: all units), for links to pass pages. */
  unit?: number | null;
  /** What the tree does not tell of the whole, shown while nothing is selected. */
  facts: ReactNode;
  /** Blocks open in the bars at first (default: the front end and optimization). */
  initiallyOpen?: (n: FlameNode) => boolean;
}

export function TimeTree({ m, root, unit = null, facts, initiallyOpen }: Props) {
  const [selected, setSelected] = useState<FlameNode>(root);
  const [hovered, setHovered] = useState<FlameNode | null>(null);
  const [reveal, setReveal] = useState<FlameNode | null>(null);
  const [state, setState] = useState<TreeState>(() => ({
    open: new Set([root, ...root.children.filter(initiallyOpen ?? ((c) => c.ref === "frontend" || c.ref === "backend"))]),
    shown: new Map(),
  }));

  const select = (n: FlameNode, from: "chart" | "bars") => {
    // Selecting the selected block again clears the selection.
    if (n === selected) {
      setSelected(root);
      return;
    }
    setSelected(n);
    if (from === "bars") return;
    // Open the bars down to it, listing enough siblings to include it.
    const open = new Set(state.open);
    const shown = new Map(state.shown);
    for (let c = n, p = n.parent; p; c = p, p = p.parent) {
      open.add(p);
      const index = orderedChildren(p).kids.indexOf(c);
      if (index >= (shown.get(p) ?? STEP)) shown.set(p, index + 1);
    }
    open.add(n);
    setState({ open, shown });
    setReveal(n);
  };

  const linkOf = (n: FlameNode) => {
    if (typeof n.ref !== "number") return undefined;
    if (n.kind === "header" && m.headerMap.has(n.ref)) return href.header(n.ref);
    if (n.kind === "group" && m.groupMap.has(n.ref)) return href.group(n.ref);
    if (n.kind === "unit") return href.unit(n.ref);
    if (n.kind === "pass") {
      let u = unit;
      for (let a = n.parent; a && u === null; a = a.parent) if (a.kind === "unit" && typeof a.ref === "number") u = a.ref;
      return href.pass(n.ref, u);
    }
    const f = n.kind === "fn" ? m.fnMap.get(n.ref) : undefined;
    return f && href.fn(f.group, f.key);
  };

  return (
    <div className="time-tree">
      <Flame root={root} selected={selected} onSelect={(n) => select(n, "chart")} hovered={hovered} onHover={setHovered} />
      <BarTree
        root={root}
        state={state}
        onState={setState}
        selected={selected}
        onSelect={(n) => select(n, "bars")}
        hovered={hovered}
        onHover={setHovered}
        reveal={reveal}
        linkOf={linkOf}
        facts={facts}
      />
    </div>
  );
}
