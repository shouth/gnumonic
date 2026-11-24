// SPDX-License-Identifier: Apache-2.0
//
// A tree of measured time as bars: each row a part of the time, indented
// under the part it belongs to, its bar as long as its share of the whole,
// with the time and the share beside it. Which rows are open, selected and
// hovered is held by the caller, so that a chart can share it.

import { useEffect, useRef, type ReactNode } from "react";
import type { FlameNode } from "../data/flame";
import { dur, functionParts, pathParts, pct } from "../format";
import { colorClass, unitsOf } from "./Flame";
import { Icon, Name } from "./ui";

export const STEP = 10;

/**
 * Children in display order: phases as GCC runs them, the rest by time; what
 * is not attributed, or not in the report, always shows, last.
 */
export function orderedChildren(n: FlameNode): { kids: FlameNode[]; unattributed: FlameNode[] } {
  if (n.kind === "root") return { kids: n.children, unattributed: [] };
  const last = (c: FlameNode) => c.ref === "whole" || c.kind === "rest" || c.kind === "omitted" || c.kind === "gc";
  return {
    kids: n.children.filter((c) => !last(c)).sort((a, b) => b.value - a.value),
    unattributed: n.children.filter(last),
  };
}

export interface TreeState {
  open: Set<FlameNode>;
  /** How many children of a node are listed. */
  shown: Map<FlameNode, number>;
}

interface Props {
  root: FlameNode;
  state: TreeState;
  onState: (s: TreeState) => void;
  selected: FlameNode;
  onSelect: (n: FlameNode) => void;
  hovered: FlameNode | null;
  onHover: (n: FlameNode | null) => void;
  /** Bring this row into view when it changes. */
  reveal: FlameNode | null;
  /** A page about the row's subject, if any. */
  linkOf?: (n: FlameNode) => string | undefined;
  /** What the tree does not tell of the whole, shown while nothing is selected. */
  facts: ReactNode;
  /** Whether children divide their parent's time, so that the rows not listed add up. */
  partition?: boolean;
}

type Row = { kind: "node"; n: FlameNode; depth: number } | { kind: "more"; parent: FlameNode; depth: number; count: number; value: number };

const INDENT = 16;

export function BarTree(p: Props) {
  const { root, state } = p;
  const elements = useRef(new Map<FlameNode, HTMLDivElement>());

  useEffect(() => {
    if (p.reveal) elements.current.get(p.reveal)?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [p.reveal]);

  const rows: Row[] = [];
  const walk = (n: FlameNode, depth: number) => {
    rows.push({ kind: "node", n, depth });
    if (n !== root && !state.open.has(n)) return;
    const { kids, unattributed } = orderedChildren(n);
    const limit = state.shown.get(n) ?? STEP;
    kids.slice(0, limit).forEach((c) => walk(c, depth + 1));
    const more = kids.slice(limit);
    if (more.length) rows.push({ kind: "more", parent: n, depth: depth + 1, count: more.length, value: more.reduce((a, c) => a + c.value, 0) });
    unattributed.forEach((c) => walk(c, depth + 1));
  };
  walk(root, 0);

  const toggle = (n: FlameNode) => {
    const open = new Set(state.open);
    if (open.has(n)) open.delete(n);
    else open.add(n);
    p.onState({ ...state, open });
  };
  const show = (n: FlameNode, count: number) => p.onState({ ...state, shown: new Map(state.shown).set(n, count) });
  const share = (v: number) => Math.min(v / Math.max(root.value, 1), 1);

  return (
    <>
      <Selected n={p.selected} root={root} facts={p.facts} link={p.linkOf?.(p.selected)} onClose={() => p.onSelect(p.selected)} />
    <div className="bar-tree" onMouseLeave={() => p.onHover(null)}>
      {rows.map((r, i) => {
        if (r.kind === "more") {
          return (
            <div key={i} className="bt-row" onClick={() => show(r.parent, (state.shown.get(r.parent) ?? STEP) + 50)}>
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
                {p.partition !== false && (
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
        const open = n === root || state.open.has(n);
        const label = "bt-label" + (n.kind === "header" || n.kind === "group" || n.kind === "fn" || n.kind === "pass" || n.kind === "unit" ? " mono" : "");
        const link = p.linkOf?.(n);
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
              (n === p.selected && n !== root ? " selected" : "") +
              (n === p.hovered ? " hovered" : "")
            }
            onClick={() => p.onSelect(n)}
            onMouseEnter={() => p.onHover(n)}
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
            </span>
            <span className="bt-bars">
              <span className={"bt-bar" + (n.own === undefined ? "" : " two")} style={{ width: `calc((100% - 130px) * ${share(n.value)})` }}>
                {n.own !== undefined && <span style={{ width: `${(100 * n.own) / Math.max(n.value, 1)}%` }} />}
              </span>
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
      <div className="im-bar">
        <div className="im-line">
          <span className="im-name" title={root.label}>{root.label}</span>
        </div>
        <div className="im-facts">{facts}</div>
      </div>
    );
  }
  const name = n.name ?? n.label;
  const kind = KINDS[n.kind];
  return (
    <div className="im-bar">
      <div className="im-line">
        {kind && <span className="im-kind">{kind}</span>}
        <span className={"im-name" + (kind ? " mono" : "")} title={name}>
          {link ? (
            <a className="name-link" href={link}>
              {nameOf(n, name)}
            </a>
          ) : (
            nameOf(n, name)
          )}
        </span>
        <span className="im-open" />
        <button className="im-close" aria-label="Clear the selection" onClick={onClose}>
          <Icon name="close" />
        </button>
      </div>
      <div className="im-facts">
        <span className="im-fact">
          <b>{dur(n.value)}</b>
        </span>
        {!n.summed && (
          <span className="im-fact">
            <b>{pct(n.value, root.value)}</b>
          </span>
        )}
        {unitsOf(n) && (
          <span className="im-fact">
            in <b>{unitsOf(n)}</b>
          </span>
        )}
      </div>
    </div>
  );
}
