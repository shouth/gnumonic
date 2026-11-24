// SPDX-License-Identifier: Apache-2.0
//
// A tree of measured time as bars: each row a part of the time, indented
// under the part it belongs to, its bar as long as its share of the whole,
// with the time and the share beside it. Which rows are open, selected and
// hovered is in a state that a chart can share.

import { useEffect, useRef, useState, type ReactNode } from "react";
import type { FlameNode } from "../data/flame";
import { dur, functionParts, pathParts, pct } from "../format";
import { colorClass, unitsOf } from "./Flame";
import { Fact, Icon, Name, SelectionBar } from "./ui";

const STEP = 10;

/**
 * Children in display order: phases as GCC runs them, the rest by time; what
 * is not attributed, or not in the report, always shows, last.
 */
function orderedChildren(n: FlameNode): { kids: FlameNode[]; unattributed: FlameNode[] } {
  if (n.inOrder) return { kids: n.children, unattributed: [] };
  const last = (c: FlameNode) => c.kind === "whole" || c.kind === "rest" || c.kind === "omitted" || c.kind === "gc";
  return {
    kids: n.children.filter((c) => !last(c)).sort((a, b) => b.value - a.value),
    unattributed: n.children.filter(last),
  };
}

/** Which rows are open, selected (the whole when none is) and hovered. */
export interface TreeState {
  root: FlameNode;
  open: Set<FlameNode>;
  /** How many children of a node are listed. */
  shown: Map<FlameNode, number>;
  selected: FlameNode;
  hovered: FlameNode | null;
  /** The row to bring into view. */
  reveal: FlameNode | null;
}

export interface Tree extends TreeState {
  set: (change: Partial<TreeState>) => void;
  hover: (n: FlameNode | null) => void;
  /** Selects a row, or none when it is selected. From a chart, the rows down to it are opened and brought into view. */
  select: (n: FlameNode, from?: "chart") => void;
}

/** The state of a tree, which starts anew with another root. */
export function useTree(root: FlameNode, initiallyOpen: (n: FlameNode) => boolean = () => false): Tree {
  const initial = (): TreeState => ({ root, open: new Set(root.children.filter(initiallyOpen)), shown: new Map(), selected: root, hovered: null, reveal: null });
  const [held, setHeld] = useState(initial);
  const state = held.root === root ? held : initial();
  const set = (change: Partial<TreeState>) => setHeld({ ...state, ...change });
  const select = (n: FlameNode, from?: "chart") => {
    if (n === state.selected) return set({ selected: root });
    if (from === undefined) return set({ selected: n });
    const open = new Set(state.open).add(n);
    const shown = new Map(state.shown);
    for (let c = n, p = n.parent; p; c = p, p = p.parent) {
      open.add(p);
      const index = orderedChildren(p).kids.indexOf(c);
      if (index >= (shown.get(p) ?? STEP)) shown.set(p, index + 1);
    }
    set({ selected: n, open, shown, reveal: n });
  };
  return { ...state, set, select, hover: (hovered) => set({ hovered }) };
}

interface Props {
  tree: Tree;
  /** A page about the row's subject, if any. */
  linkOf: (n: FlameNode) => string | undefined;
  /** What the tree does not tell of the whole, shown while nothing is selected. */
  facts: ReactNode;
  /** Whether children divide their parent's time, so that the rows not listed add up. */
  partition?: boolean;
}

type Row = { kind: "node"; n: FlameNode; depth: number } | { kind: "more"; parent: FlameNode; depth: number; count: number; value: number };

const INDENT = 16;

export function BarTree({ tree, linkOf, facts, partition = true }: Props) {
  const { root, open: openRows, shown, selected, hovered, reveal } = tree;
  const elements = useRef(new Map<FlameNode, HTMLDivElement>());

  useEffect(() => {
    if (reveal) elements.current.get(reveal)?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [reveal]);

  const rows: Row[] = [];
  const walk = (n: FlameNode, depth: number) => {
    rows.push({ kind: "node", n, depth });
    if (n !== root && !openRows.has(n)) return;
    const { kids, unattributed } = orderedChildren(n);
    const limit = shown.get(n) ?? STEP;
    kids.slice(0, limit).forEach((c) => walk(c, depth + 1));
    const more = kids.slice(limit);
    if (more.length) rows.push({ kind: "more", parent: n, depth: depth + 1, count: more.length, value: more.reduce((a, c) => a + c.value, 0) });
    unattributed.forEach((c) => walk(c, depth + 1));
  };
  walk(root, 0);

  const toggle = (n: FlameNode) => {
    const next = new Set(openRows);
    if (!next.delete(n)) next.add(n);
    tree.set({ open: next });
  };
  const show = (n: FlameNode, count: number) => tree.set({ shown: new Map(shown).set(n, count) });
  const share = (v: number) => Math.min(v / Math.max(root.value, 1), 1);

  return (
    <>
      <Selected n={selected} root={root} facts={facts} link={linkOf(selected)} onClose={() => tree.select(selected)} />
      <div className="bar-tree" onMouseLeave={() => tree.hover(null)}>
        {rows.map((r, i) => {
          if (r.kind === "more") {
            return (
              <div key={i} className="bt-row" onClick={() => show(r.parent, (shown.get(r.parent) ?? STEP) + 50)}>
                <span className="bt-name" style={{ paddingLeft: (r.depth - 1) * INDENT + 18 }}>
                  <span className="bt-more">{r.count} more</span>
                  {r.count > 50 && (
                    <button
                      className="bt-all"
                      onClick={(e) => {
                        e.stopPropagation();
                        show(r.parent, Infinity);
                      }}
                    >
                      show all
                    </button>
                  )}
                </span>
                <span className="bt-bars">
                  {partition && (
                    <span className="bt-value muted">
                      {dur(r.value)}
                      <span className="muted">{pct(r.value, root.value)}</span>
                    </span>
                  )}
                </span>
              </div>
            );
          }
          const n = r.n;
          // The whole is always open.
          const has = n.children.length > 0 && n !== root;
          const open = n === root || openRows.has(n);
          const label = "bt-label" + (n.kind === "header" || n.kind === "group" || n.kind === "fn" || n.kind === "pass" || n.kind === "unit" ? " mono" : "");
          const link = linkOf(n);
          const text = nameOf(n);
          return (
            <div
              key={i}
              ref={(el) => {
                if (el) elements.current.set(n, el);
                else elements.current.delete(n);
              }}
              className={
                "bt-row " +
                colorClass(n) +
                (n.kind === "rest" ? " rest" : n.kind === "omitted" || n.kind === "gc" ? " omitted" : "") +
                (n.summed ? " summed" : "") +
                (r.depth === 0 || n.kind === "phase" ? " top" : "") +
                (n === selected && n !== root ? " selected" : "") +
                (n === hovered ? " hovered" : "")
              }
              onClick={() => tree.select(n)}
              onMouseEnter={() => tree.hover(n)}
            >
              <span className="bt-name" style={{ paddingLeft: Math.max(r.depth - 1, 0) * INDENT }} title={n.title ? `${n.label}: ${n.title}` : n.label}>
                {n !== root && (
                  <button
                    className="twisty"
                    disabled={!has}
                    aria-label={open ? "Collapse" : "Expand"}
                    onClick={(e) => {
                      e.stopPropagation();
                      toggle(n);
                    }}
                  >
                    {has && <Icon name="chevron" className={open ? "open" : ""} />}
                  </button>
                )}
                {link ? (
                  <a className={label + " name-link"} href={link} onClick={(e) => e.stopPropagation()}>
                    {text}
                  </a>
                ) : (
                  <span className={label}>{text}</span>
                )}
                {n.gloss && <span className="bt-gloss">{n.gloss}</span>}
              </span>
              <span className="bt-bars">
                <span className={"bt-bar" + (n.overlaps ? " hatched" : "")} style={{ width: `calc((100% - 130px) * ${share(n.value)})` }} />
                <span className="bt-value">
                  {dur(n.value)}
                  {n.summed ? (
                    <span className="muted">{unitsOf(n) ? `in ${unitsOf(n)}` : "in all"}</span>
                  ) : (
                    <span className="muted">{pct(n.value, root.value)}{unitsOf(n) && ` in ${unitsOf(n)}`}</span>
                  )}
                </span>
              </span>
            </div>
          );
        })}
      </div>
    </>
  );
}

function nameOf(n: FlameNode, name = n.label) {
  if (n.parent === undefined) return name;
  switch (n.kind) {
    case "header":
    case "unit": return <Name parts={pathParts(name)} />;
    case "group":
    case "fn": return <Name parts={functionParts(name)} />;
    case "pass": return <Name parts={["", name, ""]} />;
    default: return name;
  }
}

const KINDS: Partial<Record<FlameNode["kind"], string>> = { header: "header", group: "function", fn: "function", pass: "pass", unit: "unit" };

/** The selected row: its name, its time, and the way to its page. While nothing is selected, the whole and what the tree does not tell of it. */
function Selected({ n, root, facts, link, onClose }: { n: FlameNode; root: FlameNode; facts: ReactNode; link?: string; onClose: () => void }) {
  if (n === root) {
    return (
      <SelectionBar name={root.label} title={root.label}>
        {facts}
      </SelectionBar>
    );
  }
  const name = n.name ?? n.label;
  const kind = KINDS[n.kind];
  const shown = nameOf(n, name);
  return (
    <SelectionBar
      kind={kind}
      mono={kind !== undefined}
      title={name}
      name={
        link ? (
          <a className="name-link" href={link}>
            {shown}
          </a>
        ) : (
          shown
        )
      }
      onClose={onClose}
    >
      <Fact value={dur(n.value)} />
      {!n.summed && <Fact value={pct(n.value, root.value)} />}
      {n.gloss && <span className="im-fact">{n.gloss}</span>}
      {unitsOf(n) && (
        <span className="im-fact">
          in <b>{unitsOf(n)}</b>
        </span>
      )}
    </SelectionBar>
  );
}
