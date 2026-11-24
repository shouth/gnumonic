// SPDX-License-Identifier: Apache-2.0
//
// Checks a generated report.html: the totals its page computes must equal the
// text report's (gnumonic report --json).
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
check("groups", M.groups.slice(0, 40).map((g) => [S[g.group], g.total, g.bodies?.ns ?? 0, g.inSeveral, g.allUnits, g.keys.length]),
      R.functions.groups.slice(0, 40).map((g) => [g.name, g.passes_ns, g.front_end_ns, g.in_several_ns, g.units, g.instances]));
check("all groups", [M.groups.length, M.groups.reduce((a, g) => a + g.inSeveral, 0)], [R.functions.groups.length, R.functions.groups.reduce((a, g) => a + g.in_several_ns, 0)]);
// In the text report, what several units optimize is part of what they process.
check("optimization in several units", M.fns.filter((f) => f.units.size > 1).reduce((a, f) => a + f.total, 0), R.functions.functions.filter((f) => f.units > 1).reduce((a, f) => a + f.passes_ns, 0));
check("passes", M.passes.slice(0, 15).map((p) => [S[p.name], p.self, p.units.size]), R.passes.slice(0, 15).map((p) => [p.name, p.self_ns, p.units]));
check("phases", M.phases.map((p) => p.total), R.phases.map((p) => p.ns));
const byPath = (rows) => rows.sort(([a], [b]) => (a < b ? -1 : 1));
check("headers", byPath(M.headers.map((h) => [S[h.file], h.units.size, M.below(h.file).total, M.below(h.file).own])),
      byPath(R.causes.includes.filter((h) => h.included_by_project).map((h) => [h.path, h.units_including, h.below_ns, h.own_ns])));
// What is below a header over the build is the sum over its units, and its units at least those reading it.
for (const h of M.headers) {
  const below = M.below(h.file);
  const units = [...M.belowByUnit(h.file)];
  const sum = (pick) => units.reduce((a, [, t]) => a + pick(t), 0);
  check("below " + S[h.file], [below.total, below.own, below.units], [sum((t) => t.total), sum((t) => t.own), units.length]);
  check("units of " + S[h.file], [...h.units].filter((u) => !M.belowByUnit(h.file).has(u)), []);
}
check("timevars", M.timevars.slice(0, 10).map((t) => [t.name, t.wall]), R.timevars.slice(0, 10).map((t) => [t.name, t.wall_ns]));
console.log(failures ? `${failures} problem(s)` : "all checks passed", `(units ${D.units.source.length}, function rows ${D.functions.unit.length})`);
process.exit(failures ? 1 : 0);
