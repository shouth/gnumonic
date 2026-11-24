// SPDX-License-Identifier: Apache-2.0
//
// Renders the pages of a report without a browser, to see that none fails.
// Usage: node scripts/render.mjs report.html

import { readFileSync } from "node:fs";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";
import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { createServer } from "vite";

const html = readFileSync(process.argv[2], "utf8");
const data = html.match(/<script id="gnumonic-data"[^>]*>([^<]*)<\/script>/)[1];
const view = JSON.parse(gunzipSync(Buffer.from(data, "base64")).toString("utf8"));

const server = await createServer({
  root: dirname(dirname(fileURLToPath(import.meta.url))),
  server: { middlewareMode: true, hmr: false, ws: false, watch: null },
  appType: "custom",
  logLevel: "error",
  optimizeDeps: { noDiscovery: true, include: [] },
});
let failures = 0;
let pages = 0;
try {
  const { buildModel } = await server.ssrLoadModule("/src/data/model.ts");
  const { Report } = await server.ssrLoadModule("/src/App.tsx");
  const m = buildModel(view);
  const render = (hash, found = true) => {
    globalThis.location = { hash };
    pages++;
    try {
      const out = renderToString(createElement(Report, { m }));
      if (out.includes("Not found") === found) throw new Error(found ? "not found" : "expected not to be found");
    } catch (e) {
      failures++;
      console.log("RENDER ERROR", hash, String(e.stack).split("\n").slice(0, 4).join(" | "));
    }
  };
  for (const tab of ["", "units", "functions", "headers", "passes"]) render("#/" + tab);
  for (const u of m.units) render(`#/units/${u}`);
  for (const g of m.groups.slice(0, 20)) {
    render(`#/functions/${g.group}`);
    for (const k of g.keys.slice(0, 2)) render(`#/functions/${g.group}/${k}`);
  }
  for (const f of [...m.headerMap.keys()].slice(0, 40)) render(`#/headers/${f}`);
  for (const n of [...m.passSelf(null).keys()].slice(0, 20)) {
    render(`#/passes/${n}`);
    render(`#/passes/${n}/units/0`);
  }
  for (const page of ["units", "functions", "headers", "passes"]) render(`#/${page}/999999999`, false);
} finally {
  await server.close();
}
console.log(failures ? `${failures} of ${pages} pages failed` : `${pages} pages rendered`);
process.exit(failures ? 1 : 0);
