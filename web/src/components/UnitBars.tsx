// SPDX-License-Identifier: Apache-2.0
//
// Each unit's part of a total as bars, and, where the value is the units' own
// time, the units on the build's timeline, sharing one selection: selecting a
// unit in either shows it in both, and hovering one shows it in both; a row of
// several units shows them all. Selecting it again clears the selection.

import { useMemo, type ReactNode } from "react";
import { unitsTree, type FlameNode } from "../data/flame";
import type { Model } from "../data/model";
import { href } from "../route";
import { BarTree, useTree } from "./BarTree";
import { modelRuns, Timeline } from "./Timeline";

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
  /** The values overlap those of others (see FlameNode). */
  overlaps?: boolean;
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

export function UnitBars({ m, values, label, total, measure, partition, overlaps, facts, rows }: Props) {
  const root = useMemo(() => rows ?? unitsTree(m, values, label, total, overlaps), [m, values, label, total, overlaps, rows]);
  const byUnit = useMemo(() => new Map(leaves(root).map((n) => [n.ref as number, n])), [root]);
  const tree = useTree(root);
  const runs = useMemo(() => modelRuns(m), [m]);
  const { selected, hovered } = tree;

  return (
    <div className="time-tree">
      {measure !== undefined && (
        <Timeline
          runs={runs}
          wall={m.view.build.wall_ns}
          highlight={values.size < m.nUnits ? { units: values, label: measure } : undefined}
          selected={selected === root ? null : unitsIn(selected)}
          onSelect={(u) => tree.select(byUnit.get(u) ?? root, "chart")}
          hovered={hovered && hovered !== root ? unitsIn(hovered) : NONE}
          onHover={(u) => tree.hover(u !== null ? byUnit.get(u) ?? null : null)}
        />
      )}
      <BarTree tree={tree} linkOf={(n) => (n.kind === "unit" ? href.unit(n.ref as number) : undefined)} partition={partition} facts={facts} />
    </div>
  );
}
