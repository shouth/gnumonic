// SPDX-License-Identifier: Apache-2.0
//
// Pages and their URLs (in the hash, so that the report works as a file).

import { useEffect, useState } from "react";

export type Page =
  | { page: "overview" }
  | { page: "units" }
  | { page: "functions" }
  | { page: "templates" }
  | { page: "headers" }
  | { page: "passes" }
  | { page: "unit"; unit: number }
  | { page: "function"; key: number }
  | { page: "template"; name: number }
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
      return parts.length === 2 && ok ? { page: "function", key: n[0] } : { page: "functions" };
    case "templates":
      return parts.length === 2 && ok ? { page: "template", name: n[0] } : { page: "templates" };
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
  templates: "#/templates",
  headers: "#/headers",
  passes: "#/passes",
  unit: (u: number) => `#/units/${u}`,
  fn: (key: number) => `#/functions/${key}`,
  template: (name: number) => `#/templates/${name}`,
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
