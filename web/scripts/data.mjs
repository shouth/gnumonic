// SPDX-License-Identifier: Apache-2.0
//
// Reads the data of a report without a browser, as src/data/load.ts does in one:
// of a standalone report (one file), or of a report directory (or its
// index.html), whose parts are in data/<name>.js.

import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { gunzipSync } from "node:zlib";
// The parts' coded columns, decoded as the page does (cli/src/columns.rs).
import { decodeColumns } from "../src/data/columns.ts";

/** A part's data (gzip, base64) by its name, and the names of all. */
export function reportParts(path) {
  const dir = statSync(path).isDirectory() ? path : dirname(path);
  const page = statSync(path).isDirectory() ? join(path, "index.html") : path;
  const html = readFileSync(page, "utf8");
  const id = /<meta name="gnumonic-data" content="([^"]*)">/.exec(html)?.[1];
  if (id === undefined) {
    const parts = new Map(html.matchAll(/<script id="gnumonic-([^"]*)"[^>]*>([^<]*)<\/script>/g).map((x) => [x[1], x[2]]));
    return { get: (name) => parts.get(name), names: () => [...parts.keys()] };
  }
  const file = (name) => join(dir, "data", `${name}.js`);
  return {
    get: (name) => {
      if (!existsSync(file(name))) return undefined;
      const m = /^gnumonicPart\("([^"]*)","([^"]*)","([^"]*)"\);/.exec(readFileSync(file(name), "utf8"));
      if (!m || m[1] !== id || m[2] !== name) throw new Error(`data/${name}.js is not of this report`);
      return m[3];
    },
    names: () => readdirSync(join(dir, "data")).filter((f) => f.endsWith(".js")).map((f) => f.slice(0, -3)),
  };
}

export function readReport(path) {
  const parts = reportParts(path);
  const part = (name) => {
    const data = parts.get(name);
    if (data === undefined) throw new Error(`the report has no data (${name})`);
    return decodeColumns(JSON.parse(gunzipSync(Buffer.from(data, "base64")).toString("utf8")));
  };
  const main = part("main");
  const strings = [...Array(main.string_parts).keys()].flatMap((i) => part(`strings-${i}`));
  return { view: { ...main, ...part("functions"), strings }, loadUnit: async (u) => ({ ...part(`unit-${u}`), front_end: part(`unit-front-${u}`) }), loadTemplate: async (t) => part(`template-${t}`), loadRequests: async (c) => part(`requests-${c}`), loadOnDemand: async (name) => part(name) };
}
