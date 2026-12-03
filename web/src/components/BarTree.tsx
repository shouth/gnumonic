// SPDX-License-Identifier: Apache-2.0
//
// A tree of measured time as bars: each row a part of the time, indented
// under the part it belongs to, its bar as long as its share of the whole,
// with the time and the share beside it. Which rows are open, selected and
// hovered is in a state that a chart can share.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { baked, noteMissing } from "../db/api";
import { layoutBelow, node, type FlameNode } from "../data/flame";
import { dur, estimate, functionParts, pathParts, pct, plural } from "../format";
import { colorClass, unitsOf } from "./Flame";
import { Fact, Icon, CppName, Name, SelectionBar } from "./ui";

const STEP = 5;

/**
 * Children in display order: phases as GCC runs them, the rest by time; what
 * is not attributed, or not in the report, always shows, last.
 */
/**
 * The children of a node: kinds of work (parts) first and always, as they come; then the items (files, functions,
 * lines...) by time, of which the largest are listed; then what is attributed to none.
 */
function orderedChildren(n: FlameNode): { parts: FlameNode[]; kids: FlameNode[]; unattributed: FlameNode[] } {
  if (n.inOrder) return { parts: [], kids: n.children, unattributed: [] };
  const last = (c: FlameNode) => c.kind === "rest" || c.kind === "omitted" || c.kind === "gc";
  // Lists of items come after the kinds of work, in their order.
  const part = (c: FlameNode) => c.kind === "part" || c.kind === "whole" || c.kind === "list";
  return {
    parts: n.children.filter(part),
    kids: n.children.filter((c) => !last(c) && !part(c)).sort((a, b) => b.value - a.value),
    unattributed: n.children.filter(last),
  };
}

/** How many trees are asking for what their charts show, and what waits for none to be. */
let filling = 0;
const quiet = new Set<() => void>();
const filled = () => {
  if (--filling === 0) quiet.forEach((f) => f());
};

/** A tree's data being asked for: the heavy work waits for it too. */
export function treeAsked<T>(asked: Promise<T>): Promise<T> {
  filling++;
  return asked.finally(filled);
}

/**
 * Whether no tree is asking for what its chart shows, for heavy work that is not to slow it down (the include map);
 * waited for at most `most` ms.
 */
export function useTreesQuiet(most = 4000): boolean {
  const [ok, setOk] = useState(false);
  useEffect(() => {
    if (ok) return;
    const done = () => setOk(true);
    // A tree starts asking as its data comes: not before the page has had a moment.
    const start = setTimeout(() => filling === 0 && done(), 300);
    const late = setTimeout(done, most);
    quiet.add(done);
    return () => {
      clearTimeout(start);
      clearTimeout(late);
      quiet.delete(done);
    };
  }, [ok, most]);
  return ok;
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
  /** How many times rows' children came: the tree changed. */
  version: number;
}

export interface Tree extends TreeState {
  set: (change: Partial<TreeState>) => void;
  hover: (n: FlameNode | null) => void;
  /** Selects a row, or none when it is selected. From a chart, the rows down to it are opened and brought into view. */
  select: (n: FlameNode, from?: "chart") => void;
  /** Asks for a row's children, where they come when it is opened. */
  expand: (n: FlameNode) => void;
}

/** Whether a row is open: a list is unless closed, as `open` has the lists closed. */
const isOpen = (open: Set<FlameNode>, n: FlameNode) => (n.kind === "list" ? !open.has(n) : open.has(n));

/** Opens a row in `open`. */
const opening = (open: Set<FlameNode>, n: FlameNode) => (n.kind === "list" ? open.delete(n) : open.add(n));

/** The rows open at first, as far down as all above are. */
function openFrom(root: FlameNode, open: (n: FlameNode) => boolean): Set<FlameNode> {
  const rows = new Set<FlameNode>();
  const walk = (n: FlameNode) => {
    for (const c of n.children) {
      if (!open(c)) continue;
      rows.add(c);
      walk(c);
    }
  };
  walk(root);
  return rows;
}

/**
 * The state of a tree, which starts anew with another root. Rows whose children come when opened (`load`) and that
 * are at least `fill` of the whole are asked for at once, and theirs in turn, for the chart to show them; quietly,
 * where they are not to be had.
 */
export function useTree(root: FlameNode, initiallyOpen: (n: FlameNode) => boolean = () => false, fill?: number): Tree {
  const initial = (): TreeState => ({ root, open: openFrom(root, initiallyOpen), shown: new Map(), selected: root, hovered: null, reveal: null, version: 0 });
  const [held, setHeld] = useState(initial);
  const state = held.root === root ? held : initial();
  const set = (change: Partial<TreeState>) => setHeld({ ...state, ...change });
  // Of each row whose children are asked for, the asking: shared by what asks.
  const pending = useRef(new Map<FlameNode, Promise<void>>());
  // Shown again once a frame, however many rows' children came in it.
  const frame = useRef(0);
  const loaded = (n: FlameNode, children: FlameNode[]) => {
    n.children = children;
    n.load = undefined;
    // Only what is below it moves: it stays where it is.
    layoutBelow(n);
    if (frame.current) return;
    frame.current = requestAnimationFrame(() => {
      frame.current = 0;
      setHeld((h) => ({ ...h, version: h.version + 1 }));
    });
  };
  const children = (n: FlameNode): Promise<void> => {
    let asking = pending.current.get(n);
    if (!asking) {
      asking = n.load!().then(
        (c) => loaded(n, c),
        (e) => {
          // Asked again when wanted.
          pending.current.delete(n);
          throw e;
        },
      );
      pending.current.set(n, asking);
    }
    return asking;
  };
  useEffect(() => {
    if (fill === undefined) return;
    let live = true;
    const least = root.value * fill;
    const queue: FlameNode[] = [];
    const big = (n: FlameNode) => {
      for (const c of n.children) {
        if (c.value < least) continue;
        if (c.load) queue.push(c);
        else big(c);
      }
    };
    big(root);
    // The largest first; at most so many in all; quietly where not to be had.
    let left = 300;
    const next = async (): Promise<void> => {
      while (live && left > 0) {
        queue.sort((a, b) => b.value - a.value);
        const n = queue.shift();
        if (!n) return;
        if (!n.load) continue;
        left--;
        try {
          await children(n);
          big(n);
        } catch {
          // Told of when opened.
        }
      }
    };
    // As many as a browser asks of one server at once.
    filling++;
    void Promise.all(Array.from({ length: 6 }, next)).finally(filled);
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [root, fill]);
  const expand = (n: FlameNode) => {
    if (!n.load) return;
    children(n).catch((e) => {
      noteMissing(e);
      // Not to be had (a report that keeps the largest): told so, in place of what is below.
      const none = node("not in this report", "omitted", n.value);
      none.title = "This report keeps the largest of each kind; gnumonic serve shows all of it";
      loaded(n, [none]);
    });
  };
  const select = (n: FlameNode, from?: "chart") => {
    // The smaller ones together ("N others"): all of them asked for, in the chart where they are; nothing else moves.
    if (n.count !== undefined && n.parent?.load) return expand(n.parent);
    if (n === state.selected) return set({ selected: root });
    if (from === undefined) return set({ selected: n });
    const open = new Set(state.open);
    opening(open, n);
    const shown = new Map(state.shown);
    for (let c = n, p = n.parent; p; c = p, p = p.parent) {
      opening(open, p);
      const index = orderedChildren(p).kids.indexOf(c);
      if (index >= (shown.get(p) ?? STEP)) shown.set(p, index + 1);
    }
    expand(n);
    set({ selected: n, open, shown, reveal: n });
  };
  return { ...state, set, select, expand, hover: (hovered) => set({ hovered }) };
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

/** Of a list: how many more it has than are shown, and whether it shows more than at first. */
type Row = { kind: "node"; n: FlameNode; depth: number } | { kind: "loading"; depth: number } | { kind: "more"; parent: FlameNode; depth: number; count: number; fewer: boolean; value: number; samples: number | undefined };

const INDENT = 16;

export function BarTree({ tree, linkOf: pageOf, facts, partition = true }: Props) {
  // A report in one file has no page of one row.
  const linkOf = (n: FlameNode) => (baked() ? undefined : pageOf(n));
  const { root, open: openRows, shown, selected, hovered, reveal } = tree;
  const elements = useRef(new Map<FlameNode, HTMLDivElement>());

  useEffect(() => {
    if (reveal) elements.current.get(reveal)?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [reveal]);

  const rows: Row[] = [];
  const walk = (n: FlameNode, depth: number) => {
    rows.push({ kind: "node", n, depth });
    if (n !== root && !isOpen(openRows, n)) return;
    // What is below it comes when opened; where part of it came with it, that is shown till the rest is asked for.
    if (n.load && n.children.length === 0) return void rows.push({ kind: "loading", depth: depth + 1 });
    const { parts, kids, unattributed } = orderedChildren(n);
    parts.forEach((c) => walk(c, depth + 1));
    const limit = shown.get(n) ?? STEP;
    kids.slice(0, limit).forEach((c) => walk(c, depth + 1));
    // With those not here yet ("N others", asked for when shown): one row. Where they are not to be had, they are told apart.
    const later = n.load ? unattributed.filter((c) => c.count !== undefined) : [];
    const more = [...kids.slice(limit), ...later];
    const count = more.reduce((a, c) => a + (c.count ?? 1), 0);
    const fewer = limit > STEP && kids.length > STEP;
    if (count || fewer) rows.push({ kind: "more", parent: n, depth: depth + 1, count, fewer, value: more.reduce((a, c) => a + c.value, 0), samples: more.every((c) => c.samples !== undefined) ? more.reduce((a, c) => a + c.samples!, 0) : undefined });
    unattributed.filter((c) => !later.includes(c)).forEach((c) => walk(c, depth + 1));
  };
  walk(root, 0);

  const toggle = (n: FlameNode) => {
    const next = new Set(openRows);
    if (!next.delete(n)) next.add(n);
    if (isOpen(next, n)) tree.expand(n);
    tree.set({ open: next });
  };
  const show = (n: FlameNode, count: number) => {
    // Those not here yet, asked for.
    if (n.load) tree.expand(n);
    tree.set({ shown: new Map(shown).set(n, count) });
  };
  const fewer = (n: FlameNode) => {
    const next = new Map(shown);
    next.delete(n);
    tree.set({ shown: next });
  };
  // What is written after the longest bar.
  const reserve = rows.some((r) => r.kind === "node" && unitsOf(r.n) && !r.n.summed) ? 190 : 130;
  const share = (v: number) => Math.min(v / Math.max(root.value, 1), 1);

  return (
    <>
      <Selected n={selected} root={root} facts={facts} link={linkOf(selected)} onClose={() => tree.select(selected)} />
      <div className="bar-tree" onMouseLeave={() => tree.hover(null)}>
        {rows.map((r, i) => {
          if (r.kind === "loading") {
            return (
              <div key={i} className="bt-row">
                <span className="bt-name muted" style={{ paddingLeft: (r.depth - 1) * INDENT + 18 }}>
                  Loading…
                </span>
              </div>
            );
          }
          if (r.kind === "more") {
            return (
              <div key={i} className={"bt-row" + (r.count ? "" : " bt-only-fewer")} onClick={() => r.count && show(r.parent, (shown.get(r.parent) ?? STEP) + 50)}>
                <span className="bt-name" style={{ paddingLeft: (r.depth - 1) * INDENT + 18 }}>
                  {r.count > 0 && <span className="bt-more">{r.count} more</span>}
                  {r.fewer && (
                    <button
                      className="bt-all"
                      onClick={(e) => {
                        e.stopPropagation();
                        fewer(r.parent);
                      }}
                    >
                      show fewer
                    </button>
                  )}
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
                  {partition && r.count > 0 && (
                    <span className="bt-value muted">
                      {r.samples === undefined ? dur(r.value) : estimate(r.value, r.samples)}
                      <span className="muted">{pct(r.value, root.value)}</span>
                    </span>
                  )}
                </span>
              </div>
            );
          }
          const n = r.n;
          // The whole is always open.
          const has = (n.children.length > 0 || n.load !== undefined) && n !== root;
          const open = n === root || isOpen(openRows, n);
          const label = "bt-label" + (n.kind === "header" || n.kind === "group" || n.kind === "fn" || n.kind === "pass" || n.kind === "unit" || n.kind === "request" || n.kind === "place" ? " mono" : "");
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
                (n.kind === "rest" ? " rest" : n.kind === "omitted" || n.kind === "gc" ? " omitted" : n.kind === "list" ? " list" : "") +
                (n.summed ? " summed" : "") +
                (r.depth === 0 || n.kind === "phase" ? " top" : "") +
                (n === selected && n !== root ? " selected" : "") +
                (n === hovered ? " hovered" : "")
              }
              onClick={() => tree.select(n)}
              onMouseEnter={() => tree.hover(n)}
            >
              <span className="bt-name" style={{ paddingLeft: Math.max(r.depth - 1, 0) * INDENT }} title={CPP_KINDS.has(n.kind) ? n.title : n.title ? `${n.label}: ${n.title}` : n.label}>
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
                {n.gloss && <span className={"bt-gloss" + (n.glossIsCode ? " mono code" : "")}>{n.gloss}</span>}
              </span>
              <span className="bt-bars">
                <span className={"bt-bar" + (n.overlaps ? " hatched" : "") + (n.parts ? " parted" : "")} style={{ width: `calc((100% - ${reserve}px) * ${share(n.value)})` }}>
                  {n.parts?.map((q) => <span key={q.tone} className={"tone-" + q.tone} style={{ width: `${(100 * q.value) / Math.max(n.value, 1)}%` }} />)}
                </span>
                <span className="bt-value">
                  {timeOfNode(n)}
                  {n.summed ? (
                    <span className="muted">{unitsOf(n) ? `in ${unitsOf(n)}` : "in all"}</span>
                  ) : (
                    <span className="muted">{pct(n.value, root.value)}{unitsOf(n) && ` in ${unitsOf(n)}`}{few(n) && ` · ${few(n)}`}</span>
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

/** The time of a row, as an estimate if it is one. */
function timeOfNode(n: FlameNode): string {
  return n.samples === undefined ? dur(n.value) : estimate(n.value, n.samples);
}

/** How many samples an estimate is of, when it is few. */
function few(n: FlameNode): string | undefined {
  return n.samples !== undefined && n.samples < 100 ? plural(n.samples, "sample") : undefined;
}

/** Kinds of rows named by a C++ name, which tells itself on hover. */
const CPP_KINDS = new Set<FlameNode["kind"]>(["group", "request", "fn"]);

function nameOf(n: FlameNode, name = n.label) {
  if (n.parent === undefined) return name;
  switch (n.kind) {
    case "header":
    case "place":
    case "unit": return <Name parts={pathParts(name)} />;
    case "group":
    case "request":
    case "fn": return <CppName parts={functionParts(name)} />;
    case "pass": return <Name parts={["", name, ""]} />;
    default: return name;
  }
}

const KINDS: Partial<Record<FlameNode["kind"], string>> = { header: "header", group: "function", request: "template", place: "place", fn: "function", pass: "pass", unit: "unit" };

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
      <Fact value={timeOfNode(n)} title={n.samples === undefined ? undefined : `Estimated, of ${plural(n.samples, "sample")}`} />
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
