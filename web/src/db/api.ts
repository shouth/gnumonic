// SPDX-License-Identifier: Apache-2.0
//
// What the pages show, asked of gnumonic serve: a named query of the CLI's
// (cli/src/db/report/queries.sql) with the parameters that tell what a page is
// of; a list's window, a part of a tree, the include map, as the server shapes
// them. Answers are JSON: integers as numbers (times in ns fit: 2^53 ns is 104
// days), ids as the text the queries make of them. A report in one file has the
// answers asked ahead in it (cli/src/db/bake.rs), gzipped, by the same keys.

export type Value = number | string | boolean | null | Value[];
export type Row = Record<string, Value>;

/** Whether the page is served (gnumonic serve), so that it can ask what it wants. */
export const served = once(() => typeof document !== "undefined" && document.querySelector('meta[name="gnumonic-serve"]') !== null);

/** Whether the page has answers asked ahead in it: a report in one file. */
export const baked = once(() => typeof document !== "undefined" && document.querySelector('meta[name="gnumonic-baked"]') !== null);

/** What is told once, the page being what it is: asked as often as rows are drawn. */
function once<T>(f: () => T): () => T {
  let told: { value: T } | null = null;
  return () => (told ??= { value: f() }).value;
}

/** An answer a report in one file does not have: it keeps the largest of each kind. */
export class NotBaked extends Error {
  constructor(key: string) {
    super(`not in this report: ${key}`);
  }
}

const missing = new Set<() => void>();

/** Called when a page asks for what the report does not have. */
export function onMissing(f: () => void): () => void {
  missing.add(f);
  return () => missing.delete(f);
}

/** Tells that what a page shows is not all there, where the cause is an answer not baked. */
export function noteMissing(cause: unknown) {
  if (cause instanceof NotBaked) missing.forEach((f) => f());
}

/** The key of a named query with its parameters: the parameters sorted by name. */
function keyOf(name: string, params: Record<string, string | number>): string {
  const sorted = Object.entries(params).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  const search = new URLSearchParams(sorted.map(([k, v]) => [k, String(v)])).toString();
  return search ? `${name}?${search}` : name;
}

let scripts: Map<string, HTMLScriptElement> | null = null;

/** A baked answer's bytes: it is base64 of them gzipped. */
async function bakedBytes(key: string): Promise<Uint8Array> {
  scripts ??= new Map([...document.querySelectorAll<HTMLScriptElement>("script[data-q]")].map((s) => [s.dataset.q!, s]));
  const script = scripts.get(key);
  if (!script) throw new NotBaked(key);
  const text = atob(script.textContent!.trim());
  const packed = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) packed[i] = text.charCodeAt(i);
  const stream = new Blob([packed]).stream().pipeThrough(new DecompressionStream("gzip"));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

/** A baked answer: JSON, as served. */
async function bakedJson<T>(key: string): Promise<T> {
  return JSON.parse(new TextDecoder().decode(await bakedBytes(key))) as T;
}

/** What a list's page is given (cli/src/db/lists.rs): of the rows a search and filter keep, a window, in an order. */
export interface ListAnswer<R> {
  /** The list's rows, and those the search and filter keep. */
  total: number;
  matched: number;
  /** The largest of each numeric order over all rows: the scale of its bars. */
  max: Record<string, number>;
  rows: R[];
}

/** What a list's page asks: the order, a search, files taken in and left out, the window. */
export interface ListAsk {
  sort?: string;
  asc?: boolean;
  q?: string;
  in?: string[];
  out?: string[];
  offset?: number;
  limit?: number;
}

function listSearch(a: ListAsk): string {
  const q = new URLSearchParams();
  if (a.sort) q.set("sort", a.sort);
  if (a.asc) q.set("asc", "1");
  if (a.q) q.set("q", a.q);
  for (const k of a.in ?? []) q.append("in", k);
  for (const k of a.out ?? []) q.append("out", k);
  if (a.offset) q.set("offset", String(a.offset));
  if (a.limit !== undefined) q.set("limit", String(a.limit));
  return q.toString();
}

async function json<T>(response: Response): Promise<T> {
  if (!response.ok) throw new Error(await response.text());
  return (await response.json()) as T;
}

/**
 * A window of a list. A report in one file has the list's largest rows only, in its first order: what is asked of it
 * is that, whatever the asking.
 */
export function list<R>(name: string, a: ListAsk): Promise<ListAnswer<R>> {
  if (!served()) return ask(`list/${name}`, () => bakedJson<ListAnswer<R>>(`list/${name}`));
  const search = listSearch(a);
  const url = `api/list/${encodeURIComponent(name)}${search ? "?" + search : ""}`;
  return ask(url, async () => json<ListAnswer<R>>(await fetch(url)));
}

/** A group, a directory or a file of where a list's files were found, with what the list's rows in it come to. */
export interface FileNode {
  key: string;
  label: string;
  mono: boolean;
  title?: string;
  file: boolean;
  rows: number;
  sum: number;
  /** The keys it is in. */
  above: string[];
  children: FileNode[];
}

/** The tree of where a list's files were found. */
export function listFiles(name: string): Promise<FileNode[]> {
  const url = `api/list/${encodeURIComponent(name)}/files`;
  return ask(url, async () => json<FileNode[]>(await fetch(url)));
}

/** A node of a tree the server builds (cli/src/db/flame.rs), depth first. */
export interface TreeRow {
  id: string;
  parent: string | null;
  ord: number;
  label: string;
  kind: string;
  /** What kind of node it is: the answer's `what` tells it. */
  what: string;
  ns: number;
  est_ns: number;
  samples: number;
  units: number | null;
  file: string | null;
  function: string | null;
  line: number | null;
  template: string | null;
  pass: string | null;
  gloss: string | null;
  code: boolean;
  name: string | null;
  in_order: boolean;
  /** There is more below it than was answered. */
  more: boolean;
  /** Of a node that stands for several left out ("N others"): how many. */
  count: number | null;
  /** Of a chain of requests: of `ns`, parsing's and optimization's. */
  parse_ns: number | null;
  passes_ns: number | null;
}

export interface TreeAnswer {
  nodes: TreeRow[];
  what: Record<string, string>;
}

/** Of one unit or all (''): below a node ('' the root), to a depth, without items smaller than a part of it. */
export interface TreeAsk {
  unit: string;
  below: string;
  depth?: number;
  least?: number;
}

/** The trees the server builds: of compile time, and the chains of requests (of all units: no unit). */
export type TreeName = "compile" | "requests";

/** A tree the server builds; a report in one file has the whole build's tree of compile time, from the root. */
export async function tree(name: TreeName, ask: TreeAsk): Promise<TreeAnswer> {
  if (!served()) {
    const key = `tree/${name}`;
    if (ask.unit !== "" || ask.below !== "") throw new NotBaked(key);
    return bakedJson<TreeAnswer>(key);
  }
  const q = new URLSearchParams(name === "compile" ? { unit: ask.unit, below: ask.below } : { below: ask.below });
  if (ask.depth !== undefined) q.set("depth", String(ask.depth));
  if (ask.least !== undefined) q.set("least", String(ask.least));
  return json<TreeAnswer>(await fetch(`api/tree/${name}?${q}`));
}

/** The include map as the server lays it out (cli/src/db/includes.rs). */
export interface MapAnswer {
  columns: number;
  files: {
    file: string;
    name: string;
    spelled: string | null;
    kind: "source" | "project" | "external";
    column: number;
    row: number;
    value: number;
    own: number;
    optimization: number;
    optimization_own: number;
  }[];
  /** `from` and `to` are of `files`; the units, base64 of 32-bit words (little endian), bit r for unit r. */
  edges: { id: number; from: number; to: number; units: string; read: string }[];
}

/** The include map of a unit, or all (''); or of the paths through a file (`around`). A report in one file has the whole build's. */
export async function includeMap(unit: string, around?: string): Promise<MapAnswer> {
  if (!served()) {
    const key = "map/includes";
    if (unit !== "" || around !== undefined) throw new NotBaked(key);
    return bakedJson<MapAnswer>(key);
  }
  const q = new URLSearchParams({ unit });
  if (around !== undefined) q.set("around", around);
  return json<MapAnswer>(await fetch(`api/map/includes?${q}`));
}

export interface Rows<R = Row> {
  columns: string[];
  rows: R[];
}

/** How many answers are kept: what comes again (a page gone back to) is there at once. */
const KEPT = 300;
const asking = new Map<string, Promise<unknown>>();
const kept = new Map<string, unknown>();

/**
 * An answer, by a key that tells the question: asked once and kept, as what the report shows does not change while it
 * is open; the same question asked again while it is asked waits for that. One that fails is asked again next time.
 */
export function ask<T>(key: string, get: () => Promise<T>): Promise<T> {
  const had = answered<T>(key);
  if (had) return Promise.resolve(had.value);
  let asked = asking.get(key) as Promise<T> | undefined;
  if (!asked) {
    asked = get().then((value) => {
      kept.set(key, value);
      // The longest unused go first.
      for (const old of kept.keys()) {
        if (kept.size <= KEPT) break;
        kept.delete(old);
      }
      return value;
    });
    asking.set(key, asked);
    void asked.then(
      () => asking.delete(key),
      () => asking.delete(key),
    );
  }
  return asked;
}

/** An answer kept, at once; undefined where there is none yet. */
export function answered<T>(key: string): { value: T } | undefined {
  if (!kept.has(key)) return undefined;
  const value = kept.get(key) as T;
  // Used now: last to go.
  kept.delete(key);
  kept.set(key, value);
  return { value };
}

/** A named query's rows. */
export function named<R = Row>(name: string, params: Record<string, string | number> = {}): Promise<R[]> {
  const key = keyOf(name, params);
  const url = `api/q/${encodeURIComponent(name)}${key.includes("?") ? key.slice(key.indexOf("?")) : ""}`;
  return ask(url, async () => (served() ? json<Rows<R>>(await fetch(url)) : bakedJson<Rows<R>>(key))).then((a) => a.rows);
}
