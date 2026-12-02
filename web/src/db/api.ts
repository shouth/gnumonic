// SPDX-License-Identifier: Apache-2.0
//
// What the pages show, asked of the session's database: a named query of the
// CLI's (cli/src/db/queries.sql) with the parameters that tell what a page is
// of, or a query of one's own. Answers are Arrow IPC, read into rows of plain
// values: integers as numbers (times in ns fit: 2^53 ns is 104 days), ids as
// the text the queries make of them.

import { tableFromIPC, type Table } from "apache-arrow";

export type Value = number | string | boolean | null | Value[];
export type Row = Record<string, Value>;

/** Whether the page is served (gnumonic serve), so that it can ask what it wants. */
export const served = () => document.querySelector('meta[name="gnumonic-serve"]') !== null;

/** A query's answer: its columns, in order, and its rows. */
export interface Rows<R = Row> {
  columns: string[];
  rows: R[];
}

function plain(v: unknown): Value {
  if (v === null || v === undefined) return null;
  if (typeof v === "bigint") return Number(v);
  if (typeof v === "number" || typeof v === "string" || typeof v === "boolean") return v;
  // A list: Arrow's vector of it.
  if (typeof v === "object" && v !== null && "toArray" in v) return [...(v as { toArray(): unknown[] }).toArray()].map(plain);
  return String(v);
}

function rowsOf<R>(table: Table): Rows<R> {
  const columns = table.schema.fields.map((f) => f.name);
  const vectors = columns.map((_, i) => table.getChildAt(i)!);
  const rows: R[] = new Array(table.numRows);
  for (let r = 0; r < table.numRows; r++) {
    const row: Row = {};
    for (let c = 0; c < columns.length; c++) row[columns[c]] = plain(vectors[c].get(r));
    rows[r] = row as R;
  }
  return { columns, rows };
}

async function answer<R>(response: Response): Promise<Rows<R>> {
  if (!response.ok) throw new Error(await response.text());
  return rowsOf<R>(tableFromIPC(new Uint8Array(await response.arrayBuffer())));
}

const asked = new Map<string, Promise<Rows<unknown>>>();

/** A named query's rows; the same question is asked once. */
export function named<R = Row>(name: string, params: Record<string, string | number> = {}): Promise<R[]> {
  const search = new URLSearchParams(Object.entries(params).map(([k, v]) => [k, String(v)])).toString();
  const url = `api/q/${encodeURIComponent(name)}${search ? "?" + search : ""}`;
  let answered = asked.get(url);
  if (!answered) {
    answered = fetch(url).then((r) => answer<unknown>(r));
    asked.set(url, answered);
    answered.catch(() => asked.delete(url));
  }
  return answered.then((a) => a.rows as R[]);
}
