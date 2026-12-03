// SPDX-License-Identifier: Apache-2.0
//
// A sortable, filterable table. Rows are links when they lead to a page.
// Only the visible rows are rendered, so it holds any number of rows.

import { baked } from "../db/api";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { Icon } from "./ui";
import { query, setQuery } from "../route";
import { useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";

/** What is measured: units and the front end, optimization, passes, or GCC's own timers. */
export type Tone = "unit" | "front" | "back" | "other" | "pass" | "timer";

export interface Column<T> {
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
  rows: T[];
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

export function Table<T>(p: Props<T>) {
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

  const sorted = useMemo(() => {
    let rows = p.rows;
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
  }, [p.rows, p.columns, p.search, filter, sort, asc]);

  const limited = p.limit !== undefined && !all && !filter && sorted.length > p.limit;
  const rows = limited ? sorted.slice(0, p.limit) : sorted;

  useLayoutEffect(() => {
    const el = body.current;
    if (el) setOffset(el.getBoundingClientRect().top + window.scrollY);
  });

  const virt = useWindowVirtualizer({
    count: rows.length,
    estimateSize: () => ROW,
    overscan: 10,
    scrollMargin: offset,
  });

  const grid = p.columns.map((c) => c.width ?? (c.bar ? "240px" : c.num ? "120px" : "minmax(0, 1fr)")).join(" ");
  // The largest value of each bar column, over all rows (filtering keeps the scale).
  const maxOf = useMemo(() => {
    const m = new Map<string, number>();
    for (const c of p.columns) if (c.bar) m.set(c.id, p.rows.reduce((a, r) => Math.max(a, Number(c.value(r)) || 0), 1));
    return m;
  }, [p.rows, p.columns]);
  const showTools = (p.search && p.rows.length > 10) || p.tools || p.filter;

  return (
    <div className="table">
      {showTools && (
        <div className="table-tools">
          {p.search && p.rows.length > 10 && <input type="search" placeholder={`Filter ${p.noun}…`} value={filter} onChange={(e) => setFilter(e.target.value)} />}
          {p.filter}
          {filter && <span className="muted">{sorted.length} of {p.rows.length}</span>}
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
        {virt.getVirtualItems().map((v) => {
          const r = rows[v.index];
          const style = { gridTemplateColumns: grid, transform: `translateY(${v.start - offset}px)`, height: ROW };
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
      {rows.length === 0 && <div className="empty muted">No {p.noun}</div>}
      {limited && (
        <button className="more" onClick={() => setAll(true)}>
          Show all {sorted.length} {p.noun}
        </button>
      )}
    </div>
  );
}
