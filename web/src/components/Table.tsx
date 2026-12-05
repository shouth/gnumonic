// SPDX-License-Identifier: Apache-2.0
//
// A sortable, filterable table. Rows are links when they lead to a page.
// Only the visible rows are rendered, so it holds any number of rows.
//
// Its rows are given (`rows`), or are a list of the server's (`list`): then
// the server sorts, searches and filters them, and the table asks for the
// windows of them that come into view. A report in one file has a list's
// largest rows only, which the table sorts and searches itself.

import { baked, list as askList, served, type ListAnswer } from "../db/api";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { Icon } from "./ui";
import { query, setQuery } from "../route";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";

/** What is measured: units and preprocessing, parsing, optimization, passes, or GCC's own timers. */
export type Tone = "unit" | "pre" | "parse" | "optimization" | "other" | "pass" | "timer";

export interface Column<T> {
  /** Of a list's, the order the server knows it by. */
  id: string;
  label: string;
  /** What the value measures (shown on hover). */
  title?: string;
  num?: boolean;
  /** CSS grid track. */
  width?: string;
  value: (r: T) => number | string;
  render?: (r: T) => ReactNode;
  /** Draw a bar beside the value, relative to the column's largest. */
  bar?: boolean;
  /** What the bar measures, which its color tells (as in the trees). */
  tone?: Tone;
  /** The parts of the bar, from the left, when it is of several things that add up. */
  parts?: (r: T) => { value: number; tone: Tone; hatched?: boolean }[];
  /** The values overlap between rows, so that they do not add up: the bars are hatched. */
  overlaps?: boolean;
}

interface Props<T> {
  /** The rows, or the server's list they are of. */
  rows?: T[];
  list?: string;
  /** Of a list's: the files taken in and left out (see Filter). */
  files?: { in: string[]; out: string[] };
  columns: Column<T>[];
  rowKey: (r: T) => string | number;
  href?: (r: T) => string | undefined;
  sort?: string;
  search?: (r: T) => string;
  noun: string;
  /** Show this many rows until the reader asks for all. */
  limit?: number;
  /** Put at the right end of the row with the search (what the list is by, say). */
  tools?: ReactNode;
  /** Put beside the search: filters. */
  filter?: ReactNode;
  /** Keep the search and the order in the URL's query (of a page's main list). */
  inUrl?: boolean;
}

const ROW = 30;
const NONE: never[] = [];
/** Rows asked of the server at once. */
const WINDOW = 200;

/** What the server has told of a list, for one order, search and filter. */
interface Window<T> {
  key: string;
  total: number;
  matched: number;
  max: Record<string, number>;
  rows: Map<number, T>;
}

/** The search as it is when typing pauses. */
function useSettled(text: string, ms = 200): string {
  const [settled, setSettled] = useState(text);
  useEffect(() => {
    const t = setTimeout(() => setSettled(text), ms);
    return () => clearTimeout(t);
  }, [text, ms]);
  return settled;
}

export function Table<T>(p: Props<T>) {
  const remote = p.list !== undefined && served();
  const first = p.sort ?? p.columns.find((c) => c.num)?.id ?? p.columns[0].id;
  const kept = p.inUrl ? query() : null;
  const [sort, setSortState] = useState(() => {
    const s = kept?.get("sort");
    return s && p.columns.some((c) => c.id === s) ? s : first;
  });
  const [asc, setAscState] = useState(() => kept?.get("asc") === "1");
  const [filter, setFilterState] = useState(() => kept?.get("q") ?? "");
  const setSort = (s: string) => {
    setSortState(s);
    if (p.inUrl) setQuery({ sort: s === first ? null : s });
  };
  const setAsc = (a: boolean) => {
    setAscState(a);
    if (p.inUrl) setQuery({ asc: a ? "1" : null });
  };
  const setFilter = (f: string) => {
    setFilterState(f);
    if (p.inUrl) setQuery({ q: f || null });
  };
  const [all, setAll] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const [offset, setOffset] = useState(0);

  // A report in one file: the list's largest rows, and how many it has.
  const [bakedList, setBakedList] = useState<ListAnswer<T> | null>(null);
  useEffect(() => {
    if (p.list === undefined || served()) return;
    askList<T>(p.list, {}).then(setBakedList, () => setBakedList({ total: 0, matched: 0, max: {}, rows: [] }));
  }, [p.list]);
  const given = (p.list === undefined ? p.rows : bakedList?.rows) ?? NONE;

  // Of the server's list: the windows asked for this order, search and filter.
  const settled = useSettled(filter);
  const askKey = JSON.stringify({ sort, asc, q: settled, files: p.files });
  const [win, setWin] = useState<Window<T> | null>(null);
  const asking = useRef(new Set<string>());
  const ask = (start: number) => {
    const at = `${askKey} ${start}`;
    if (!remote || asking.current.has(at)) return;
    asking.current.add(at);
    askList<T>(p.list!, { sort, asc, q: settled, in: p.files?.in, out: p.files?.out, offset: start, limit: WINDOW }).then(
      (a) =>
        setWin((w) => {
          const rows = w && w.key === askKey ? new Map(w.rows) : new Map<number, T>();
          a.rows.forEach((r, i) => rows.set(start + i, r));
          return { key: askKey, total: a.total, matched: a.matched, max: a.max, rows };
        }),
      () => asking.current.delete(at),
    );
  };
  useEffect(() => {
    asking.current.clear();
    ask(0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [askKey, remote]);
  const current = win && win.key === askKey ? win : null;

  const sorted = useMemo(() => {
    if (remote) return [];
    let rows = given;
    if (filter && p.search) {
      const q = filter.toLowerCase();
      rows = rows.filter((r) => p.search!(r).toLowerCase().includes(q));
    }
    const col = p.columns.find((c) => c.id === sort) ?? p.columns[0];
    const keyed = rows.map((r) => [col.value(r), r] as const);
    keyed.sort((a, b) => {
      const c = typeof a[0] === "string" ? a[0].localeCompare(b[0] as string) : (a[0] as number) - (b[0] as number);
      return asc ? c : -c;
    });
    return keyed.map((k) => k[1]);
  }, [remote, given, p.columns, p.search, filter, sort, asc]);

  const limited = !remote && p.limit !== undefined && !all && !filter && sorted.length > p.limit;
  const localRows = limited ? sorted.slice(0, p.limit) : sorted;
  const count = remote ? (current?.matched ?? 0) : localRows.length;
  const total = remote ? (current?.total ?? 0) : given.length;
  const rowAt = (i: number): T | undefined => (remote ? current?.rows.get(i) : localRows[i]);

  useLayoutEffect(() => {
    const el = body.current;
    if (el) setOffset(el.getBoundingClientRect().top + window.scrollY);
  });

  const virt = useWindowVirtualizer({
    count,
    estimateSize: () => ROW,
    overscan: 10,
    scrollMargin: offset,
  });
  // The windows that come into view, asked for.
  const items = virt.getVirtualItems();
  useEffect(() => {
    if (!remote || !current) return;
    for (const v of items) if (!current.rows.has(v.index)) ask(Math.floor(v.index / WINDOW) * WINDOW);
  });

  const grid = p.columns.map((c) => c.width ?? (c.bar ? "240px" : c.num ? "120px" : "minmax(0, 1fr)")).join(" ");
  // The largest value of each bar column, over all rows (filtering keeps the scale).
  const maxOf = useMemo(() => {
    const m = new Map<string, number>();
    for (const c of p.columns) {
      if (!c.bar) continue;
      m.set(c.id, remote ? Math.max(current?.max[c.id] ?? 1, 1) : given.reduce((a, r) => Math.max(a, Number(c.value(r)) || 0), 1));
    }
    return m;
  }, [remote, current, given, p.columns]);
  const searchable = p.search !== undefined && total > 10;
  const showTools = searchable || p.tools || p.filter;
  const narrowed = remote ? current !== null && current.matched < current.total : filter !== "";

  return (
    <div className="table">
      {bakedList && bakedList.total > bakedList.rows.length && (
        <p className="note">
          The largest {bakedList.rows.length.toLocaleString("en-US")} of {bakedList.total.toLocaleString("en-US")} {p.noun}: this report keeps the largest of each list.{" "}
          <span className="mono">gnumonic serve</span> shows all, and the pages of each.
        </p>
      )}
      {showTools && (
        <div className="table-tools">
          {searchable && <input type="search" placeholder={`Filter ${p.noun}…`} value={filter} onChange={(e) => setFilter(e.target.value)} />}
          {p.filter}
          {narrowed && (
            <span className="muted">
              {count.toLocaleString("en-US")} of {total.toLocaleString("en-US")}
            </span>
          )}
          {p.tools && <div className="table-tools-end">{p.tools}</div>}
        </div>
      )}
      <div className="thead" style={{ gridTemplateColumns: grid }}>
        {p.columns.map((c) => (
          <button
            key={c.id}
            className={"th" + (c.num ? " num" : "") + (c.id === sort ? " sorted" : "")}
            title={c.title}
            onClick={() => {
              if (c.id === sort) setAsc(!asc);
              else {
                setSort(c.id);
                setAsc(!c.num);
              }
            }}
          >
            {c.label}
            {c.id === sort && <Icon name={asc ? "up" : "down"} />}
          </button>
        ))}
      </div>
      <div ref={body} className="tbody" style={{ height: virt.getTotalSize() }}>
        {items.map((v) => {
          const r = rowAt(v.index);
          const style = { gridTemplateColumns: grid, transform: `translateY(${v.start - offset}px)`, height: ROW };
          // Not here yet: asked for.
          if (r === undefined) return <div key={`row ${v.index}`} className="tr pending" style={style} />;
          const cells = p.columns.map((c) =>
            c.bar ? (
              <span key={c.id} className="td num with-bar">
                <span className="td-bar">
                  {(c.parts?.(r) ?? [{ value: Number(c.value(r)) || 0, tone: c.tone ?? "unit" }]).map((q, i) => (
                    <span key={i} className={"tone-" + q.tone + (c.overlaps || ("hatched" in q && q.hatched) ? " hatched" : "")} style={{ width: `${(100 * q.value) / (maxOf.get(c.id) ?? 1)}%` }} />
                  ))}
                </span>
                <span>{c.render ? c.render(r) : c.value(r)}</span>
              </span>
            ) : (
              <span key={c.id} className={"td" + (c.num ? " num" : "")}>
                {c.render ? c.render(r) : c.value(r)}
              </span>
            ),
          );
          // A report in one file has no page of one row.
          const to = baked() ? undefined : p.href?.(r);
          return to ? (
            <a key={p.rowKey(r)} className="tr link-row" href={to} style={style}>
              {cells}
            </a>
          ) : (
            <div key={p.rowKey(r)} className="tr" style={style}>
              {cells}
            </div>
          );
        })}
      </div>
      {count === 0 && (!remote || current) && <div className="empty muted">No {p.noun}</div>}
      {limited && (
        <button className="more" onClick={() => setAll(true)}>
          Show all {sorted.length} {p.noun}
        </button>
      )}
    </div>
  );
}
