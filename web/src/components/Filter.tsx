// SPDX-License-Identifier: Apache-2.0
//
// Filtering a list by where the preprocessor found the files its rows are of:
// a button beside the list's search opens a popover with the groups of files
// (searched directories, beside the sources, the system's) as a tree down to
// directories and files, each with how many rows are of it and what they come
// to (the server's, cli/src/db/lists.rs); the button shows when anything is.
// Choosing a directory takes in all in it; taking off something in it leaves
// it out, and so on further down: a row is shown by what is chosen of the
// nearest that its file is in. With nothing taken in, all rows are shown.

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { listFiles, served, type FileNode as Node } from "../db/api";
import { query, setQuery } from "../route";

/**
 * The filter of a list of the server's by where its files were found: what is taken in and left out, for the list to
 * ask with, and the button that chooses it; none in a report in one file. `of` and `format` tell what the sums are.
 */
export function useListFilter(list: string, measure: { of: string; format: (n: number) => string }): { files: { in: string[]; out: string[] }; control: ReactNode } {
  // By key: whether it is taken in (true) or left out (false).
  const [chosen, setChosenState] = useState<Map<string, boolean>>(() => {
    const q = query();
    return new Map([...q.getAll("in").map((k) => [k, true] as const), ...q.getAll("out").map((k) => [k, false] as const)]);
  });
  const setChosen = (c: Map<string, boolean>) => {
    setChosenState(c);
    setQuery({ in: [...c].filter(([, v]) => v).map(([k]) => k), out: [...c].filter(([, v]) => !v).map(([k]) => k) });
  };
  const [tree, setTree] = useState<Node[] | null>(null);
  useEffect(() => {
    if (!served()) return;
    listFiles(list).then(setTree, () => setTree([]));
  }, [list]);
  // What each key is in.
  const above = useMemo(() => {
    const of = new Map<string, Set<string>>();
    const walk = (n: Node) => {
      of.set(n.key, new Set(n.above));
      n.children.forEach(walk);
    };
    tree?.forEach(walk);
    return of;
  }, [tree]);
  const files = useMemo(
    () => ({ in: [...chosen].filter(([, v]) => v).map(([k]) => k), out: [...chosen].filter(([, v]) => !v).map(([k]) => k) }),
    [chosen],
  );
  const control = served() && tree && tree.length > 0 ? <FilterButton tree={tree} of={measure.of} format={measure.format} chosen={chosen} setChosen={setChosen} above={above} /> : null;
  return { files, control };
}

function FilterButton(p: {
  tree: Node[];
  of: string;
  format: (n: number) => string;
  chosen: Map<string, boolean>;
  setChosen: (c: Map<string, boolean>) => void;
  above: Map<string, Set<string>>;
}) {
  const { tree, chosen, setChosen } = p;
  const [open, setOpen] = useState(false);
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => !box.current?.contains(e.target as globalThis.Node) && setOpen(false);
    const key = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", key);
    };
  }, [open]);
  const within = (key: string, of: string) => key === of || !!p.above.get(key)?.has(of);
  /** What it is by the nearest chosen above it (itself not counted), false with none. */
  const inherited = (key: string) => {
    let best: [string, boolean, number] | null = null;
    for (const [c, v] of chosen) {
      if (c === key || !within(key, c)) continue;
      const depth = p.above.get(c)?.size ?? 0;
      if (!best || depth > best[2]) best = [c, v, depth];
    }
    return best ? best[1] : false;
  };
  const stateOf = (key: string) => chosen.get(key) ?? inherited(key);
  const toggle = (key: string) => {
    const next = new Map(chosen);
    const to = !stateOf(key);
    // What is chosen in it goes with it.
    for (const c of [...next.keys()]) if (c !== key && within(c, key)) next.delete(c);
    if (to === inherited(key)) next.delete(key);
    else next.set(key, to);
    setChosen(next);
  };
  const line = (n: Node, depth: number): ReactNode => {
    const on = stateOf(n.key);
    const mixed = [...chosen].some(([c, v]) => c !== n.key && within(c, n.key) && v !== on);
    const open_ = expanded.has(n.key);
    return (
      <div key={n.key}>
        <div className="filter-choice" style={{ paddingLeft: 10 + depth * 16 }} title={n.title}>
          {n.children.length > 0 ? (
            <button
              className={"filter-expand" + (open_ ? " open" : "")}
              aria-label={open_ ? "Fold" : "Unfold"}
              onClick={() => {
                const next = new Set(expanded);
                if (open_) next.delete(n.key);
                else next.add(n.key);
                setExpanded(next);
              }}
            >
              ▸
            </button>
          ) : (
            <span className="filter-expand" />
          )}
          <label>
            <input
              type="checkbox"
              checked={on}
              ref={(el) => {
                if (el) el.indeterminate = mixed;
              }}
              onChange={() => toggle(n.key)}
            />
            <span className={"filter-label" + (n.mono ? " mono" : "") + (n.file ? "" : " dir")}>{n.label}</span>
          </label>
          <span className="filter-rows">{n.rows.toLocaleString("en-US")}</span>
          <span className="filter-sum">{p.format(n.sum)}</span>
        </div>
        {open_ && n.children.map((c) => line(c, depth + 1))}
      </div>
    );
  };
  return (
    <div className="filter" ref={box}>
      <button className={"filter-button" + (chosen.size ? " on" : "")} onClick={() => setOpen(!open)} aria-expanded={open} aria-haspopup="dialog">
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M2 3.5h12M4.5 8h7M7 12.5h2" />
        </svg>
        Filter
      </button>
      {open && (
        <div className="filter-popover" role="dialog" aria-label="Filter">
          <section>
            <div className="filter-head">
              <span>Found in</span>
              <span className="muted">rows · {p.of}</span>
            </div>
            {tree.map((n) => line(n, 0))}
          </section>
          <div className="filter-foot">
            <span className="muted">{chosen.size ? "Rows of files taken in, but those left out" : "None chosen: all rows"}</span>
            <button onClick={() => setChosen(new Map())} disabled={!chosen.size}>
              Clear
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
