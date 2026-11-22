// SPDX-License-Identifier: Apache-2.0
//
// Pages and their URLs (in the hash, so that the report works as a file).

import { useEffect, useState } from "react";

export type Page =
  | { page: "overview" }
  | { page: "units" }
  | { page: "functions" }
  | { page: "headers" }
  | { page: "compiler" }
  | { page: "unit"; unit: number }
  | { page: "group"; group: number }
  | { page: "function"; group: number; key: number }
  | { page: "header"; file: number };

export function parse(hash: string): Page {
  const parts = hash.replace(/^#\/?/, "").split("/").filter(Boolean);
  const n = parts.slice(1).map(Number);
  const ok = n.every((x) => Number.isInteger(x) && x >= 0);
  switch (parts[0]) {
    case "units":
      return parts.length === 2 && ok ? { page: "unit", unit: n[0] } : { page: "units" };
    case "functions":
      if (parts.length === 3 && ok) return { page: "function", group: n[0], key: n[1] };
      return parts.length === 2 && ok ? { page: "group", group: n[0] } : { page: "functions" };
    case "headers":
      return parts.length === 2 && ok ? { page: "header", file: n[0] } : { page: "headers" };
    case "compiler":
      return { page: "compiler" };
    default:
      return { page: "overview" };
  }
}

export const href = {
  overview: "#/",
  units: "#/units",
  functions: "#/functions",
  headers: "#/headers",
  compiler: "#/compiler",
  unit: (u: number) => `#/units/${u}`,
  group: (g: number) => `#/functions/${g}`,
  fn: (g: number, k: number) => `#/functions/${g}/${k}`,
  header: (f: number) => `#/headers/${f}`,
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
