// SPDX-License-Identifier: Apache-2.0
//
// Pages and their URLs (in the hash, so that the report works as a file).

import { useEffect, useState } from "react";

export type Page =
  | { page: "overview" }
  | { page: "units" }
  /** Functions by time, or by the code they were compiled to. */
  | { page: "functions"; by: "time" | "code" }
  | { page: "templates" }
  | { page: "headers" }
  /** The lines that request instances of templates. */
  | { page: "requests" }
  /** One of them (its row in "request-lines"). */
  | { page: "requestLine"; line: number }
  | { page: "passes" }
  | { page: "unit"; unit: number }
  | { page: "function"; key: number }
  | { page: "template"; name: number }
  | { page: "header"; file: number }
  /** A pass instance (pass tree node), over all units or in one. */
  | { page: "pass"; node: number; unit: number | null }
  /** A file of the project (a row of `sources`), as read by all units or by one. */
  | { page: "source"; row: number; unit: number | null };

/** A row of something in a URL: a whole number, not below 0. */
function index(text: string): number | null {
  return /^\d+$/.test(text) ? Number(text) : null;
}

export function parse(hash: string): Page {
  const parts = hash.replace(/^#\/?/, "").split("?")[0].split("/").filter(Boolean);
  const ids = parts.slice(1).map(index);
  const n = ids.map((x) => x ?? 0);
  const ok = !ids.includes(null);
  switch (parts[0]) {
    case "units":
      return parts.length === 2 && ok ? { page: "unit", unit: n[0] } : { page: "units" };
    case "functions":
      if (parts.length === 2 && parts[1] === "code") return { page: "functions", by: "code" };
      return parts.length === 2 && ok ? { page: "function", key: n[0] } : { page: "functions", by: "time" };
    case "templates":
      return parts.length === 2 && ok ? { page: "template", name: n[0] } : { page: "templates" };
    case "headers":
      return parts.length === 2 && ok ? { page: "header", file: n[0] } : { page: "headers" };
    case "requests":
      return parts.length === 2 && ok ? { page: "requestLine", line: n[0] } : { page: "requests" };
    case "passes":
      if (parts.length === 4 && parts[2] === "units") {
        const [node, unit] = [index(parts[1]), index(parts[3])];
        return node === null || unit === null ? { page: "passes" } : { page: "pass", node, unit };
      }
      return parts.length === 2 && ok ? { page: "pass", node: n[0], unit: null } : { page: "passes" };
    case "sources": {
      const [row, unit] = [index(parts[1] ?? ""), index(parts[3] ?? "")];
      if (row === null) return { page: "overview" };
      return parts.length === 4 && parts[2] === "units" && unit !== null ? { page: "source", row, unit } : { page: "source", row, unit: null };
    }
    default:
      return { page: "overview" };
  }
}

export const href = {
  overview: "#/",
  units: "#/units",
  functions: "#/functions",
  functionsByCode: "#/functions/code",
  templates: "#/templates",
  headers: "#/headers",
  requests: "#/requests",
  requestLine: (line: number) => `#/requests/${line}`,
  passes: "#/passes",
  unit: (u: number) => `#/units/${u}`,
  fn: (key: number) => `#/functions/${key}`,
  template: (name: number) => `#/templates/${name}`,
  header: (f: number) => `#/headers/${f}`,
  pass: (node: number, unit: number | null = null) => (unit === null ? `#/passes/${node}` : `#/passes/${node}/units/${unit}`),
  /** A file of the project, at a line. */
  source: (row: number, unit: number | null = null, line?: number) =>
    (unit === null ? `#/sources/${row}` : `#/sources/${row}/units/${unit}`) + (line ? `?line=${line}` : ""),
};

/**
 * What a page keeps of how it is shown (a list's search, order, filter): in
 * the query after its path in the hash, so that a link has it. Changing it
 * replaces the URL, not adding to the history.
 */
export function query(): URLSearchParams {
  const hash = typeof location === "undefined" ? "" : location.hash;
  const at = hash.indexOf("?");
  return new URLSearchParams(at < 0 ? "" : hash.slice(at + 1));
}

/** Sets parameters of the query (null or empty removes one; a list sets it again). */
export function setQuery(values: Record<string, string | string[] | null>) {
  if (typeof history === "undefined") return;
  const q = query();
  for (const [key, value] of Object.entries(values)) {
    q.delete(key);
    for (const v of Array.isArray(value) ? value : value ? [value] : []) q.append(key, v);
  }
  const path = location.hash.split("?")[0] || "#/";
  const text = q.toString();
  history.replaceState(history.state, "", text ? `${path}?${text}` : path);
}

export function usePage(): Page {
  const [page, setPage] = useState(() => parse(location.hash));
  useEffect(() => {
    // Where the page was scrolled to, kept in the history's entry: going back to it, it is there again, once the
    // page is as long (what it shows is read as it opens); a page newly gone to starts at its top.
    let frame = 0;
    const keep = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => history.replaceState({ ...(history.state ?? {}), pageTop: window.scrollY }, ""));
    };
    const on = () => {
      setPage(parse(location.hash));
      const top = (history.state as { pageTop?: number } | null)?.pageTop ?? 0;
      window.scrollTo(0, 0);
      if (top === 0) return;
      const until = performance.now() + 2000;
      const to = () => {
        if (document.documentElement.scrollHeight - window.innerHeight >= top) window.scrollTo(0, top);
        else if (performance.now() < until) requestAnimationFrame(to);
      };
      requestAnimationFrame(to);
    };
    window.addEventListener("hashchange", on);
    window.addEventListener("scroll", keep, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("hashchange", on);
      window.removeEventListener("scroll", keep);
    };
  }, []);
  return page;
}
