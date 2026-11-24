// SPDX-License-Identifier: Apache-2.0
//
// Checks a generated report.html: the totals its page computes must equal the
// summary's.
// Usage: node check.mjs report.html summary.json
import fs from "node:fs";
import { gunzipSync } from "node:zlib";
// The page's own code; it needs a Node that runs TypeScript (22.18 or later).
import { buildModel } from "../../../web/src/data/model.ts";

const [htmlPath, summaryPath] = process.argv.slice(2);
const html = fs.readFileSync(htmlPath, "utf8");
const data = html.match(/<script id="gnumonic-data" type="application\/octet-stream">([^<]*)<\/script>/)[1];
const D = JSON.parse(gunzipSync(Buffer.from(data, "base64")).toString("utf8"));
const M = buildModel(D);

let failures = 0;
const check = (what, a, b) => {
  if (JSON.stringify(a) === JSON.stringify(b)) return;
  failures++;
  console.log("MISMATCH", what, "\n  page:", JSON.stringify(a).slice(0, 300), "\n  text:", JSON.stringify(b).slice(0, 300));
};
const R = JSON.parse(fs.readFileSync(summaryPath, "utf8"));
const S = D.strings;
check("groups", M.groups.slice(0, 40).map((g) => [S[g.group], g.total, g.frontEnd, g.inSeveral, g.allUnits, g.keys.length]),
      R.functions.groups.slice(0, 40).map((g) => [g.name, g.passes_ns, g.front_end_ns, g.in_several_ns, g.units, g.instances]));
check("all groups", [M.groups.length, M.groups.reduce((a, g) => a + g.inSeveral, 0)], [R.functions.groups.length, R.functions.groups.reduce((a, g) => a + g.in_several_ns, 0)]);
// The time of optimization in several units is in that of both.
const severalOptimized = M.fns.filter((f) => f.units.size > 1).reduce((a, f) => a + f.total, 0);
const several = R.functions.groups.reduce((a, g) => a + g.in_several_ns, 0);
check("optimization in several units", severalOptimized > several, false);
const perPass = new Map();
D.unit_passes.node.forEach((n, i) => {
  const name = S[D.pass_tree.name[n]];
  const e = perPass.get(name) ?? { ns: 0, units: new Set() };
  e.ns += D.unit_passes.self_ns[i];
  e.units.add(D.unit_passes.unit[i]);
  perPass.set(name, e);
});
check("passes", R.passes.slice(0, 15).map((p) => [p.name, perPass.get(p.name)?.ns, perPass.get(p.name)?.units.size]), R.passes.slice(0, 15).map((p) => [p.name, p.self_ns, p.units]));
check("phases", D.phases.map((p, i) => [p.name, M.phase(i, null)]), R.phases.map(([name, ns], i) => [D.phases[i].name, ns]));
// What is read of a header in the units is what it takes itself, and what is below it is at least that.
const own = new Map();
for (const u of M.units) {
  const rows = D.includes.unit.flatMap((x, i) => (x === u ? [i] : []));
  const ns = rows.map((i) => D.includes.preprocess_ns[i]);
  rows.forEach((i) => D.includes.parent[i] >= 0 && (ns[D.includes.parent[i]] -= D.includes.preprocess_ns[i]));
  rows.forEach((i, n) => own.set(D.includes.file[i], (own.get(D.includes.file[i]) ?? 0) + ns[n]));
}
check("headers", M.headers.length, R.headers.filter((h) => h.included_by_project && !h.is_source).length);
for (const h of M.included.values()) {
  const sum = (pick) => [...h.byUnit.values()].reduce((a, t) => a + pick(t), 0);
  check("header " + S[h.file], [h.own, h.total, h.own], [sum((t) => t.own), sum((t) => t.total), own.get(h.file)]);
  if (h.total < h.own) check("below " + S[h.file], h.total, h.own);
}
check("timevars", M.timevars.slice(0, 10).map((t) => [S[t.name], t.wall]), R.timevars.slice(0, 10).map((t) => [t.name, t.wall_ns]));
console.log(failures ? `${failures} problem(s)` : "all checks passed", `(units ${D.units.source.length}, function rows ${D.functions.unit.length})`);
process.exit(failures ? 1 : 0);
