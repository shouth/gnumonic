// SPDX-License-Identifier: Apache-2.0
//
// The tree of measured time: a flame chart for its shape and bars for its
// numbers, sharing one selection. Selecting a block in the chart opens the
// bars down to it; hovering a block or a row shows it in both.

import type { ReactNode } from "react";
import type { FlameNode } from "../data/flame";
import type { Model } from "../data/model";
import { href } from "../route";
import { BarTree, useTree } from "./BarTree";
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
  /** Without it there are only bars. */
  chart?: boolean;
}

/** A template's page, or that of the only function of a name. */
function groupLink(m: Model, name: number): string | undefined {
  if (m.templateMap.has(name)) return href.template(name);
  const keys = m.groupMap.get(name)?.keys ?? [];
  return keys.length === 1 ? href.fn(keys[0]) : undefined;
}

const frontAndBack = (n: FlameNode) => n.ref === "frontend" || n.ref === "backend";

export function TimeTree({ m, root, unit = null, facts, initiallyOpen = frontAndBack, chart = true }: Props) {
  const tree = useTree(root, initiallyOpen);
  const linkOf = (n: FlameNode) => {
    if (typeof n.ref !== "number") return undefined;
    if (n.kind === "header" && m.headerMap.has(n.ref)) return href.header(n.ref);
    if (n.kind === "group") return groupLink(m, n.ref);
    if (n.kind === "place") return href.header(n.ref);
    if (n.kind === "unit") return href.unit(n.ref);
    if (n.kind === "pass") {
      let u = unit;
      for (let a = n.parent; a && u === null; a = a.parent) if (a.kind === "unit" && typeof a.ref === "number") u = a.ref;
      return href.pass(n.ref, u);
    }
    const f = n.kind === "fn" || n.kind === "request" ? m.fnMap.get(n.ref) : undefined;
    return f && href.fn(f.key);
  };
  return (
    <div className={chart ? "time-tree" : undefined}>
      {chart && <Flame root={root} selected={tree.selected} onSelect={(n) => tree.select(n, "chart")} hovered={tree.hovered} onHover={tree.hover} />}
      <BarTree tree={tree} linkOf={linkOf} facts={facts} />
    </div>
  );
}
