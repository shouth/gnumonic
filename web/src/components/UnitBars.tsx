// SPDX-License-Identifier: Apache-2.0
//
// Each unit's part of a total as bars, and, where the value is the units' own
// time, the units on the build's timeline, sharing one selection: selecting a
// unit in either shows it in both, and hovering one shows it in both; a row of
// several units shows them all. Selecting it again clears the selection.

import { useMemo, useState, type ReactNode } from "react";
import { unitsTree, type FlameNode } from "../data/flame";
import type { Model } from "../data/model";
import { href } from "../route";
import { BarTree, STEP, orderedChildren, type TreeState } from "./BarTree";
import { Timeline } from "./Timeline";

interface Props {
  m: Model;
  /** Each unit's part. Units not in it are faded on the timeline. */
  values: Map<number, number>;
  /** The first row: what the total is. */
  label: string;
  total: number;
  /** What the value is, shown on the timeline's tooltip. Without it there is no timeline. */
  measure?: string;
  /** Whether the parts add up to the total (false for overlapping wall times). */
  partition: boolean;
  /** Of each unit's part, what is not shared with others; the rest is hatched. */
  own?: Map<number, number>;
  /** What the tree does not tell of the whole, shown while nothing is selected. */
  facts: ReactNode;
  /** The rows, when they are not one per unit. */
  rows?: FlameNode;
}

const NONE: ReadonlySet<number> = new Set();

/** The units of a row. */
function unitsIn(n: FlameNode): Set<number> {
  return n.kind === "unit" ? new Set([n.ref as number]) : new Set(n.children.flatMap((c) => [...unitsIn(c)]));
}

function leaves(n: FlameNode): FlameNode[] {
  return n.kind === "unit" ? [n] : n.children.flatMap(leaves);
}

export function UnitBars({ m, values, label, total, measure, partition, own, facts, rows }: Props) {
  const root = useMemo(() => rows ?? unitsTree(m, values, label, total, own), [m, values, label, total, own, rows]);
  const byUnit = useMemo(() => new Map(leaves(root).map((n) => [n.ref as number, n])), [root]);
  const [selected, setSelected] = useState<FlameNode | null>(null);
  const [hovered, setHovered] = useState<FlameNode | null>(null);
  const [reveal, setReveal] = useState<FlameNode | null>(null);
  const [state, setState] = useState<TreeState>({ open: new Set([root]), shown: new Map() });

  const select = (n: FlameNode | null | undefined, from: "chart" | "bars") => {
    if (!n || n === root || n === selected) {
      setSelected(null);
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
    setState({ open, shown });
    setReveal(n);
  };

  return (
    <div className="time-tree">
      {measure !== undefined && (
        <Timeline
          m={m}
          highlight={values.size < m.nUnits ? { units: values, label: measure } : undefined}
          selected={selected && unitsIn(selected)}
          onSelect={(u) => select(byUnit.get(u), "chart")}
          hovered={hovered && hovered !== root ? unitsIn(hovered) : NONE}
          onHover={(u) => setHovered(u !== null ? byUnit.get(u) ?? null : null)}
        />
      )}
      <BarTree
        root={root}
        state={state}
        onState={setState}
        selected={selected ?? root}
        onSelect={(n) => select(n, "bars")}
        hovered={hovered}
        onHover={setHovered}
        reveal={reveal}
        linkOf={(n) => (n.kind === "unit" ? href.unit(n.ref as number) : undefined)}
        partition={partition}
        facts={facts}
      />
    </div>
  );
}
