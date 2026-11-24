// SPDX-License-Identifier: Apache-2.0
//
// Pages and their URLs (in the hash, so that the report works as a file).

import { useEffect, useState } from "react";

export type Page =
  | { page: "overview" }
  | { page: "units" }
  | { page: "functions" }
  | { page: "headers" }
  | { page: "passes" }
  | { page: "unit"; unit: number }
  | { page: "group"; group: number }
  | { page: "function"; group: number; key: number }
  | { page: "header"; file: number }
  /** A pass instance (pass tree node), over all units or in one. */
  | { page: "pass"; node: number; unit: number | null };

/** A row of something in a URL: a whole number, not below 0. */
function index(text: string): number | null {
  return /^\d+$/.test(text) ? Number(text) : null;
}

export function parse(hash: string): Page {
  const parts = hash.replace(/^#\/?/, "").split("/").filter(Boolean);
  const ids = parts.slice(1).map(index);
  const n = ids.map((x) => x ?? 0);
  const ok = !ids.includes(null);
  switch (parts[0]) {
    case "units":
      return parts.length === 2 && ok ? { page: "unit", unit: n[0] } : { page: "units" };
    case "functions":
      if (parts.length === 3 && ok) return { page: "function", group: n[0], key: n[1] };
      return parts.length === 2 && ok ? { page: "group", group: n[0] } : { page: "functions" };
    case "headers":
      return parts.length === 2 && ok ? { page: "header", file: n[0] } : { page: "headers" };
    case "passes":
      if (parts.length === 4 && parts[2] === "units") {
        const [node, unit] = [index(parts[1]), index(parts[3])];
        return node === null || unit === null ? { page: "passes" } : { page: "pass", node, unit };
      }
      return parts.length === 2 && ok ? { page: "pass", node: n[0], unit: null } : { page: "passes" };
    default:
      return { page: "overview" };
  }
}

export const href = {
  overview: "#/",
  units: "#/units",
  functions: "#/functions",
  headers: "#/headers",
  passes: "#/passes",
  unit: (u: number) => `#/units/${u}`,
  group: (g: number) => `#/functions/${g}`,
  fn: (g: number, k: number) => `#/functions/${g}/${k}`,
  header: (f: number) => `#/headers/${f}`,
  pass: (node: number, unit: number | null = null) => (unit === null ? `#/passes/${node}` : `#/passes/${node}/units/${unit}`),
};

export function usePage(): Page {
  const [page, setPage] = useState(() => parse(location.hash));
  useEffect(() => {
    const on = () => {
      setPage(parse(location.hash));
      window.scrollTo(0, 0);
    };
    window.addEventListener("hashchange", on);
    return () => window.removeEventListener("hashchange", on);
  }, []);
  return page;
}
