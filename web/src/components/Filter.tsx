// SPDX-License-Identifier: Apache-2.0
//
// Filtering a list by where the preprocessor found the files its rows are of:
// a button beside the list's search opens a popover with the groups of files
// (searched directories, beside the sources, the system's) as a tree down to
// directories and files, each with how many rows are of it and what they come
// to; the button shows when anything is. Choosing a
// directory takes in all in it; taking off something in it leaves it out,
// and so on further down: a row is shown by what is chosen of the nearest
// that its file is in. With nothing taken in, all rows are shown.

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
/** A file, by its number. */
type Sid = number;

/** What the filter needs to know of files: where the preprocessor found them. */
export interface FileGroupSource {
  /** The groups: the directories the preprocessor searched, and those beside the sources and of the system. */
  fileGroups: { name: string; system: boolean }[];
  groupOfFile(file: Sid): number | undefined;
  /** The searched directory a file is in ("" beside the sources). */
  underOfFile(file: Sid): string | undefined;
  str(file: Sid): string;
}
import { query, setQuery } from "../route";

/** A group, a directory or a file, with what the rows of the list in it come to. */
interface Node {
  key: string;
  label: string;
  mono: boolean;
  title?: string;
  file: boolean;
  children: Node[];
  rows: number;
  sum: number;
}

/** The name of a group of files, short enough for a line. */
const shortGroup = (name: string) => (name.startsWith("/") ? "…/" + name.split("/").slice(-2).join("/") : name);

function groupTitle(name: string, system: boolean): string {
  if (system) return "Files the preprocessor found in system directories: the compiler's own, and those of -isystem";
  if (name === "beside the sources") return "Files the preprocessor found in no directory it searched: units' sources, and files beside them";
  return `Files the preprocessor found in ${name}, a directory it searched (-I)`;
}

/**
 * The keys from a file's group down to it, and the labels of the levels. A
 * key is a path as the report shows it, the same in other reports: of a
 * searched directory, itself; of the groups beside the sources and of the
 * system's, which are of no one directory, BESIDE and SYSTEM.
 */
function chainOf(m: FileGroupSource, file: Sid): { group: number; keys: string[]; parts: string[] } | null {
  const g = m.groupOfFile(file);
  const under = m.underOfFile(file);
  if (g === undefined || under === undefined) return null;
  const path = m.str(file);
  const rel = under && path.startsWith(under + "/") ? path.slice(under.length + 1) : path;
  const system = m.fileGroups[g].system;
  const parts = [...(system && under ? [under] : []), ...rel.split("/").filter(Boolean)];
  const root = system ? SYSTEM : under ? under : BESIDE;
  // Below a searched directory, its path goes on; elsewhere paths start anew.
  const keys = [root];
  let at = system || !under ? "" : under;
  parts.forEach((p, i) => {
    at = i === 0 && (system || !under) ? p : at + "/" + p;
    keys.push(at);
  });
  return { group: g, keys, parts };
}

const BESIDE = ":beside";
const SYSTEM = ":system";

/**
 * Rows of a list filtered by where the files they are of were found, and the
 * button that does it. `measure` is what the sums are of: a measure in which
 * rows do not overlap.
 */
export function useFileFilter<T>(
  m: FileGroupSource,
  rows: T[],
  fileOf: (r: T) => Sid,
  measure: { of: string; value: (r: T) => number; format: (n: number) => string },
): { rows: T[]; control: ReactNode } {
  // By key: whether it is taken in (true) or left out (false).
  const [chosen, setChosenState] = useState<Map<string, boolean>>(() => {
    const q = query();
    return new Map([...q.getAll("in").map((k) => [k, true] as const), ...q.getAll("out").map((k) => [k, false] as const)]);
  });
  const setChosen = (c: Map<string, boolean>) => {
    setChosenState(c);
    setQuery({ in: [...c].filter(([, v]) => v).map(([k]) => k), out: [...c].filter(([, v]) => !v).map(([k]) => k) });
  };
  const chains = useMemo(() => {
    const of = new Map<Sid, ReturnType<typeof chainOf>>();
    for (const r of rows) {
      const f = fileOf(r);
      if (!of.has(f)) of.set(f, chainOf(m, f));
    }
    return of;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [m, rows]);
  // The tree: groups in their order, then what is in each.
  const tree = useMemo(() => {
    const byKey = new Map<string, Node>();
    const roots: Node[] = [];
    const fileOfKey = new Map<string, Sid>();
    for (const r of rows) {
      const chain = chains.get(fileOf(r));
      if (!chain) continue;
      const value = measure.value(r);
      if (!fileOfKey.has(chain.keys[0])) fileOfKey.set(chain.keys[0], fileOf(r));
      chain.keys.forEach((key, i) => {
        let n = byKey.get(key);
        if (!n) {
          const g = m.fileGroups[chain.group];
          n =
            i === 0
              ? { key, label: shortGroup(g.name), mono: !g.system && g.name !== "beside the sources", title: groupTitle(g.name, g.system), file: false, children: [], rows: 0, sum: 0 }
              : { key, label: chain.parts[i - 1], mono: true, file: i === chain.keys.length - 1, children: [], rows: 0, sum: 0 };
          byKey.set(key, n);
          if (i === 0) roots.push(n);
          else byKey.get(chain.keys[i - 1])!.children.push(n);
        }
        n.rows++;
        n.sum += value;
      });
    }
    // A group or directory with one directory in it is one line.
    const join = (c: Node) => {
      while (!c.file && c.children.length === 1 && !c.children[0].file) {
        const only = c.children[0];
        c.label += "/" + only.label;
        c.key = only.key;
        c.children = only.children;
      }
      c.children.forEach(join);
      c.children.sort((a, b) => b.sum - a.sum || a.label.localeCompare(b.label));
    };
    const order = new Map(roots.map((n) => [n, chains.get(fileOfKey.get(n.key)!)!.group]));
    roots.forEach(join);
    roots.sort((a, b) => order.get(a)! - order.get(b)!);
    return roots;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [m, rows, chains]);
  const shown = useMemo(() => {
    if (![...chosen.values()].some((v) => v)) return rows;
    return rows.filter((r) => {
      const keys = chains.get(fileOf(r))?.keys ?? [];
      for (let i = keys.length - 1; i >= 0; i--) {
        const v = chosen.get(keys[i]);
        if (v !== undefined) return v;
      }
      return false;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rows, chosen, chains]);
  // What each key is in: what is above it in files' chains.
  const above = useMemo(() => {
    const of = new Map<string, Set<string>>();
    for (const chain of chains.values()) {
      if (!chain) continue;
      chain.keys.forEach((k, i) => {
        if (!of.has(k)) of.set(k, new Set(chain.keys.slice(0, i)));
      });
    }
    return of;
  }, [chains]);
  const control = <FilterButton tree={tree} of={measure.of} format={measure.format} chosen={chosen} setChosen={setChosen} above={above} />;
  return { rows: shown, control };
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
