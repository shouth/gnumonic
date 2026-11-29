// SPDX-License-Identifier: Apache-2.0
//
// Checks a generated report.html: the totals its page computes must equal the
// summary's.
// Usage: node check.mjs report.html summary.json
import fs from "node:fs";
// The page's own code; it needs a Node that runs TypeScript (22.18 or later).
import { buildModel } from "../../../web/src/data/model.ts";
import { readReport } from "../../../web/scripts/data.mjs";

const [htmlPath, summaryPath] = process.argv.slice(2);
const { view: D, loadUnit, loadTemplate, loadRequests, loadOnDemand } = readReport(htmlPath);
const M = buildModel(D, loadUnit, loadTemplate, loadRequests, loadOnDemand);

let failures = 0;
const check = (what, a, b) => {
  if (JSON.stringify(a) === JSON.stringify(b)) return;
  failures++;
  console.log("MISMATCH", what, "\n  page:", JSON.stringify(a).slice(0, 300), "\n  text:", JSON.stringify(b).slice(0, 300));
};
const R = JSON.parse(fs.readFileSync(summaryPath, "utf8"));
const S = D.strings;
check("groups", M.groups.slice(0, 40).map((g) => [S[g.group], g.total, g.frontEnd, g.inSeveral, g.allUnits, g.keys.filter((k) => M.fnMap.get(k).total > 0).length]),
      R.functions.groups.slice(0, 40).map((g) => [g.name, g.passes_ns, g.front_end_ns, g.in_several_ns, g.units, g.instances]));
check("all groups", [M.groups.length, M.groups.reduce((a, g) => a + g.inSeveral, 0)], [R.functions.groups.length, R.functions.groups.reduce((a, g) => a + g.in_several_ns, 0)]);
const perPass = new Map();
D.unit_passes.node.forEach((n, i) => {
  const name = S[D.pass_tree.name[n]];
  const e = perPass.get(name) ?? { ns: 0, units: new Set() };
  e.ns += D.unit_passes.self_ns[i];
  e.units.add(D.unit_passes.unit[i]);
  perPass.set(name, e);
});
check("passes", R.passes.slice(0, 15).map((p) => [p.name, perPass.get(p.name)?.ns, perPass.get(p.name)?.units.size]), R.passes.slice(0, 15).map((p) => [p.name, p.self_ns, p.units]));
check("phases", D.phases.map((p, i) => [p.name, M.phase(i, null)]), R.phases);
// What is read of a header in the units is what it takes itself, and what is below it is at least that.
const own = new Map();
const reading = new Map();
for (const u of M.units) {
  const rows = D.includes.unit.flatMap((x, i) => (x === u ? [i] : []));
  const ns = rows.map((i) => D.includes.preprocess_ns[i]);
  rows.forEach((i) => D.includes.parent[i] >= 0 && (ns[D.includes.parent[i]] -= D.includes.preprocess_ns[i]));
  rows.forEach((i, n) => {
    const file = D.includes.file[i];
    reading.set(file, (reading.get(file) ?? new Set()).add(u));
    // A source that includes itself is no header of its own unit.
    if (file !== D.units.source[u]) own.set(file, (own.get(file) ?? 0) + ns[n]);
  });
}
const byPath = new Map(R.headers.map((h) => [h.path, h]));
check("headers", M.headers.length, R.headers.filter((h) => h.included_by_project && !h.is_source).length);
for (const h of M.included.values()) {
  const sum = (pick) => [...h.byUnit.values()].reduce((a, t) => a + pick(t), 0);
  const r = byPath.get(S[h.file]);
  // Its time is reading it and the rest of the front end's for it; the reading as the text report has it.
  check("header " + S[h.file], [h.own, h.total, h.read.own, reading.get(h.file).size], [sum((t) => t.own), sum((t) => t.total), own.get(h.file) ?? 0, r.units_including]);
  check("in the report " + S[h.file], [h.read.own, h.read.total, h.count], [r.own_ns, r.below_ns, r.files_below]);
  if (h.total < h.own || h.own < h.read.own || h.total < h.read.total) check("below " + S[h.file], [h.total, h.read.total], [h.own, h.read.own]);
}
check("timevars", M.timevars.slice(0, 10).map((t) => [S[t.name], t.wall]), R.timevars.slice(0, 10).map((t) => [t.name, t.wall_ns]));
console.log(failures ? `${failures} problem(s)` : "all checks passed", `(units ${D.units.source.length}, function rows ${D.functions.unit.length})`);
process.exit(failures ? 1 : 0);
