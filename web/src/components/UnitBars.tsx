// SPDX-License-Identifier: Apache-2.0
//
// Units on the build's timeline, and each unit's part of a total as bars,
// sharing one selection: selecting a unit in either shows it in both, and
// hovering one shows it in both. Selecting it again clears the selection.

import { useMemo, useState } from "react";
import { unitsTree, type FlameNode } from "../data/flame";
import type { Model } from "../data/model";
import { href } from "../route";
import { BarTree, STEP, type TreeState } from "./BarTree";
import { Timeline } from "./Timeline";

interface Props {
  m: Model;
  /** Each unit's part. Units not in it are faded on the timeline. */
  values: Map<number, number>;
  /** The first row: what the total is. */
  label: string;
  total: number;
  /** What the value is, shown on the timeline's tooltip. */
  measure: string;
  /** Whether the parts add up to the total (false for overlapping wall times). */
  partition: boolean;
  lane?: number;
}

export function UnitBars({ m, values, label, total, measure, partition, lane }: Props) {
  const root = useMemo(() => unitsTree(m, values, label, total), [m, values, label, total]);
  const byUnit = useMemo(() => new Map(root.children.map((n) => [n.ref as number, n])), [root]);
  const [selected, setSelected] = useState<number | null>(null);
  const [hovered, setHovered] = useState<number | null>(null);
  const [reveal, setReveal] = useState<FlameNode | null>(null);
  const [state, setState] = useState<TreeState>({ open: new Set([root]), shown: new Map() });

  const unitOf = (n: FlameNode | null) => (n && n.kind === "unit" ? (n.ref as number) : null);
  const select = (u: number | null, from: "chart" | "bars") => {
    if (u === null || u === selected || !byUnit.has(u)) {
      setSelected(null);
      return;
    }
    setSelected(u);
    if (from === "bars") return;
    const n = byUnit.get(u)!;
    const index = root.children.indexOf(n);
    if (index >= (state.shown.get(root) ?? STEP)) setState({ ...state, shown: new Map(state.shown).set(root, index + 1) });
    setReveal(n);
  };

  return (
    <div className="time-tree">
      <Timeline
        m={m}
        lane={lane}
        highlight={values.size < m.nUnits ? { units: values, label: measure } : undefined}
        selected={selected}
        onSelect={(u) => select(u, "chart")}
        hovered={hovered}
        onHover={(u) => setHovered(u !== null && byUnit.has(u) ? u : null)}
      />
      <BarTree
        root={root}
        state={state}
        onState={setState}
        selected={selected === null ? root : byUnit.get(selected)!}
        onSelect={(n) => select(unitOf(n), "bars")}
        hovered={hovered === null ? null : byUnit.get(hovered) ?? null}
        onHover={(n) => setHovered(unitOf(n))}
        reveal={reveal}
        linkOf={(n) => (n.kind === "unit" ? href.unit(n.ref as number) : undefined)}
        partition={partition}
      />
    </div>
  );
}
