// SPDX-License-Identifier: Apache-2.0
//
// Checks a generated report.html: its JavaScript totals must equal the text
// report's (gnumonic report --json), and every page must render.
// Usage: node check.mjs report.html summary.json
import fs from "node:fs";
import vm from "node:vm";
const [htmlPath, summaryPath] = process.argv.slice(2);
const html = fs.readFileSync(htmlPath, "utf8");
const data = html.match(/<script id="gnumonic-data" type="application\/octet-stream">([^<]*)<\/script>/)[1];
const code = html.match(/<script>\n"use strict";([\s\S]*)<\/script>\s*<\/body>/)[1];

// Minimal DOM stand-in: enough to run every renderer.
class El {
  constructor(id) { this.id = id; this.children = []; this.innerHTML = ""; this.textContent = id === "gnumonic-data" ? data : ""; this.dataset = {}; this.clientWidth = 1200; this.classList = {toggle() {}}; }
  appendChild(c) { this.children.push(c); return c; }
  querySelector() { return null; }
  querySelectorAll() { return []; }
  addEventListener() {}
}
const els = {};
const document = {
  getElementById: id => (els[id] ||= new El(id)),
  createElement: () => new El(""),
  querySelectorAll: () => [],
};
const location = {hash: ""};
const ctx = vm.createContext({document, location, window: {addEventListener() {}, scrollTo() {}}, atob, Blob, Response, DecompressionStream, console, Uint8Array, JSON, Math, Map, Set, Array, String, Number, Object, Promise});
vm.runInContext(code + "\n;globalThis.__get = () => ({D, M, route});", ctx);
await new Promise(r => setTimeout(r, 1500));
const {D, M, route} = ctx.__get();
if (!D) { console.log("FAILED to load:", els.subtitle.textContent); process.exit(1); }

let failures = 0;
const check = (what, a, b) => { if (JSON.stringify(a) !== JSON.stringify(b)) { failures++; console.log("MISMATCH", what, "\n  js  :", JSON.stringify(a).slice(0, 300), "\n  rust:", JSON.stringify(b).slice(0, 300)); } };
const R = JSON.parse(fs.readFileSync(summaryPath, "utf8"));
const S = D.strings;
check("groups", M.groups.slice(0, 20).map(g => [S[g.group], g.total, g.repeated, g.units.size, g.keys.size]),
      R.functions.groups.slice(0, 20).map(g => [g.name, g.passes_ns, g.repeated_ns, g.units, g.instances]));
check("repeated total", M.repeatedTotal, R.functions.functions.reduce((a, f) => a + f.repeated_ns, 0));
check("passes", M.passes.slice(0, 15).map(p => [S[p.name], p.self, p.units]), R.passes.slice(0, 15).map(p => [p.name, p.self_ns, p.units]));
check("phases", M.phaseTotals.map(p => p.ns), R.phases.map(p => p.ns));
check("headers", M.headers.slice(0, 15).map(h => [S[h.file], h.units.size, h.preprocess]),
      R.causes.includes.filter(h => h.included_by_project).slice(0, 15).map(h => [h.path, h.units_including, h.preprocess_ns]));
check("timevars", M.timevars.slice(0, 10).map(t => [t.name, t.wall]), R.timevars.slice(0, 10).map(t => [t.name, t.wall_ns]));

// Every page and some details render without throwing.
const hashes = ["overview", "timeline", "units", "functions", "headers", "compiler", "unit=0", "unit=" + (D.units.source.length - 1),
  "group=" + M.groups[0].group, "function=" + M.keys[0].key, M.headers.length ? "header=" + M.headers[0].file : "overview", "group=999999999"];
for (const h of hashes) {
  location.hash = "#" + h;
  try { route(); } catch (e) { failures++; console.log("RENDER ERROR", h, e.stack.split("\n").slice(0, 3).join(" | ")); }
}
console.log(failures ? `${failures} problem(s)` : "all checks passed", `(units ${D.units.source.length}, function rows ${D.functions.unit.length})`);
process.exit(failures ? 1 : 0);
