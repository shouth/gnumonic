// SPDX-License-Identifier: Apache-2.0
//
// Renders the pages of a report without a browser, to see that none fails, and
// checks that what the trees of time are made of adds up.
// Usage: node scripts/render.mjs report.html

import { writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { createServer } from "vite";
import { readReport } from "./data.mjs";

/** Every tree: parts are no more than the whole, and where they should be all of it they are. */
async function checkTrees(server, m, wrong) {
  const F = await server.ssrLoadModule("/src/data/flame.ts");
  const V = m.view;
  const sum = (xs) => xs.reduce((a, b) => a + b, 0);
  const walk = (what, n) => {
    if (n.value < 0) wrong(`${what}: ${n.label} is negative`);
    const parts = sum(n.children.map((c) => c.value));
    // A whole has what its parts do not say as a part, too ("not attributed"),
    // but for headers, whose own time is in no row of its own.
    if (n.children.length && (n.kind === "header" ? parts > n.value : parts !== n.value)) wrong(`${what}: the parts of ${n.label} are ${parts} of ${n.value}`);
    n.children.forEach((c) => walk(what, c));
  };
  const total = (what, n, value) => {
    if (n.value !== value) wrong(`${what}: ${n.value} instead of ${value}`);
  };
  // What a line requests: all of it, divided down the chain.
  const L = m.requestLines();
  for (let i = 0; i < Math.min(L.file.length, 64); i++) {
    const t = m.lineTrees(i);
    const n = F.lineTree(m, "line", t.front, t.back);
    total(`line ${i}`, n, L.front_ns[i] + L.back_ns[i]);
    // Its own part is what the children leave.
    const over = (x) => (x.children.reduce((a, c) => a + c.value, 0) > x.value ? wrong(`line ${i}: the parts of ${x.label} are more than it`) : x.children.forEach(over));
    over(n);
  }
  const units = [...m.units];
  const inPhase = (u, ref) => sum(V.phases.map((p, i) => ((p.optimization ? "backend" : p.name) === ref ? m.phase(i, u) : 0)));
  for (const u of units) {
    const t = F.unitTree(m, u);
    total(`unit ${u}`, t, m.wall(u));
    walk(`unit ${u}`, t);
    for (const phase of t.children) total(`unit ${u} ${phase.label}`, phase, inPhase(u, phase.ref));
  }
  // What the rest of a phase cannot make up for: the parts that were measured.
  const measured = (what, tree, unit) => {
    const front = tree.children.find((c) => c.ref === "frontend");
    if (!front) return;
    const bodies = sum(m.bodiesOf(unit).map((b) => b.ns));
    const I = V.includes;
    let read = 0;
    for (let i = 0; i < I.unit.length; i++) if (I.parent[i] < 0 && (unit === null || I.unit[i] === unit)) read += I.preprocess_ns[i];
    const pre = front.children.find((c) => c.label === "preprocessing");
    if (pre) total(`${what} preprocessing`, pre, read);
    // Trees by files have their bodies elsewhere; their total is checked above.
    if (m.frontEndOf(unit)) return;
    // The bodies are what is not preprocessing, garbage collection or left over.
    const listed = sum(front.children.filter((c) => c !== pre && c.kind !== "gc" && c.kind !== "rest").map((c) => c.value));
    if (listed !== bodies) wrong(`${what}: bodies are ${listed} instead of ${bodies}`);
  };
  for (const u of units) measured(`unit ${u}`, F.unitTree(m, u), u);
  // Optimization by files has all the functions' optimization, each once.
  const optimizing = (unit) => {
    const Fn = V.functions;
    let ns = 0;
    for (let i = 0; i < Fn.unit.length; i++) if (unit === null || Fn.unit[i] === unit) ns += Fn.passes_ns[i];
    return ns;
  };
  for (const u of [...units, null]) {
    const f = m.frontEndOf(u);
    if (f && f.back.ns.length && f.back.ns[0] !== optimizing(u)) wrong(`${u ?? "all units"}: optimization by files is ${f.back.ns[0]} instead of ${optimizing(u)}`);
  }
  const all = F.buildTree(m);
  measured("all units", all, null);
  total("all units", all, V.build.compiler_wall_ns);
  walk("all units", all);
  for (const phase of all.children) total(`all units ${phase.label}`, phase, sum(units.map((u) => inPhase(u, phase.ref))));
  for (const f of m.fns.slice(0, 300)) {
    await m.readDetails([], undefined, f.key);
    const t = F.functionTree(m, f);
    // As the list has it: its body and its optimization.
    total(`function ${m.str(f.name)}`, t, f.total + Math.max(f.bodies?.ns ?? 0, f.body));
    walk(`function ${m.str(f.name)}`, t);
    const byUnitTree = F.functionTreeByUnit(m, f);
    walk(`function ${m.str(f.name)} by unit tree`, byUnitTree);
    total(`function ${m.str(f.name)} by unit tree`, byUnitTree, t.value);
    // Its units' times are all of it; bodies in units that do not optimize it are by no unit.
    const byUnit = F.functionUnits(m, f);
    walk(`function ${m.str(f.name)} by unit`, byUnit);
    // But for less than rounding, which is no part of its own.
    if (Math.abs(byUnit.value - t.value) > t.value / 1000) wrong(`function ${m.str(f.name)} by unit: ${byUnit.value} instead of ${t.value}`);
  }
  for (const n of m.passSelf(null).keys()) {
    const t = F.passSubtree(m, null, n);
    if (t) {
      walk(`pass ${n}`, t);
      total(`pass ${n}`, t, sum([...m.passByUnit(n).values()]));
    }
  }
  for (const t of m.templates) {
    await m.readDetails([], t);
    const d = m.templateDetails(t);
    for (const way of ["up", "down"]) {
      const tree = F.requestTree(m, d, way, m.str(t.name));
      total(`template ${m.str(t.name)}`, tree, t.front);
      walk(`template ${m.str(t.name)} ${way}`, tree);
    }
    if (t.several > t.front) wrong(`${m.str(t.name)}: more in several units than in all`);
    const byUnit = F.templateUnits(m, t, d);
    if (Math.abs(byUnit.value - t.front) > t.front / 1000) wrong(`template ${m.str(t.name)}: its units have ${byUnit.value} of ${t.front}`);
    walk(`template ${m.str(t.name)} by unit`, byUnit);
    if (byUnit.children.length !== t.units) wrong(`template ${m.str(t.name)}: ${byUnit.children.length} units instead of ${t.units}`);
  }
  for (const file of [...m.headerMap.keys()].slice(0, 100)) {
    const t = F.fileTree(m, file);
    if (t) walk(`file ${m.str(file)}`, t);
    // Its front end has what the Headers tab has of it, but reading, and also
    // the instances its lines request.
    const h = m.headerMap.get(file);
    const front = t?.children.find((c) => c.ref === "frontend")?.value ?? 0;
    if (h.own - h.read.own > front) wrong(`file ${m.str(file)}: front end ${front}, less than ${h.own - h.read.own}`);
    // And its optimization has the same functions as the front end: what the Headers tab has, and the instances.
    const back = t?.children.find((c) => c.ref === "backend")?.value ?? 0;
    if (h.back.own > back) wrong(`file ${m.str(file)}: optimization ${back}, less than ${h.back.own}`);
  }
}

/** URLs with numbers that cannot be rows lead to the lists. */
async function checkRoutes(server, wrong) {
  const { parse } = await server.ssrLoadModule("/src/route.ts");
  for (const [hash, page] of [
    ["#/units/3", "unit"], ["#/units/-1", "units"], ["#/units/1.5", "units"], ["#/functions/1", "function"], ["#/functions/x", "functions"], ["#/functions/1/2", "functions"], ["#/templates/3", "template"], ["#/templates/x", "templates"],
    ["#/requests/3", "requestLine"], ["#/requests/x", "requests"],
    ["#/passes/3/units/2", "pass"], ["#/passes/-1/units/0", "passes"], ["#/passes/3/units/-1", "passes"], ["#/passes/3/units/x", "passes"], ["#/nowhere", "overview"],
    ["#/sources/2", "source"], ["#/sources/2/units/1", "source"], ["#/sources/2?line=4", "source"], ["#/sources/x", "overview"],
  ])
    if (parse(hash).page !== page) wrong(`${hash} leads to ${parse(hash).page} instead of ${page}`);
}

const { view, loadUnit, loadTemplate, loadRequests, loadOnDemand } = readReport(process.argv[2]);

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
  const m = buildModel(view, loadUnit, loadTemplate, loadRequests, loadOnDemand);
  const { detailsOf, templateOf, functionOf, partsOf } = await server.ssrLoadModule("/src/App.tsx");
  const { parse } = await server.ssrLoadModule("/src/route.ts");
  // What the overview reads as it shows: rendered here as when it is read.
  await m.readDetails([], undefined, undefined, ["front-end"]);
  const render = async (hash, found = true) => {
    globalThis.location = { hash };
    await m.readDetails(detailsOf(m, parse(hash)), templateOf(m, parse(hash)), functionOf(parse(hash)), partsOf(m, parse(hash)));
    pages++;
    try {
      const out = renderToString(createElement(Report, { m }));
      // GNUMONIC_RENDER_DUMP=<dir>: each page's HTML, by the order rendered, to compare reports.
      if (process.env.GNUMONIC_RENDER_DUMP) writeFileSync(`${process.env.GNUMONIC_RENDER_DUMP}/${String(pages).padStart(5, "0")}.html`, `<!-- ${hash} -->\n${out}`);
      if (out.includes("Not found") === found) throw new Error(found ? "not found" : "expected not to be found");
    } catch (e) {
      failures++;
      console.log("RENDER ERROR", hash, String(e.stack).split("\n").slice(0, 4).join(" | "));
    }
  };
  for (const tab of ["", "units", "functions", "functions/code", "templates", "requests", "headers", "passes"]) await render("#/" + tab);
  for (const u of m.units) await render(`#/units/${u}`);
  for (const f of m.fns.slice(0, 60)) await render(`#/functions/${f.key}`);
  // What a function requests: divided down the chains.
  {
    const F = await server.ssrLoadModule("/src/data/flame.ts");
    for (const f of m.fns.slice(0, 200)) {
      await m.readDetails([], undefined, f.key);
      const r = m.requestsOf(f.key);
      if (!r) continue;
      const root = F.functionRequestsTree(m, f, r.all.tree, r.all.back);
      const walk = (n) => {
        const parts = n.children.reduce((a, c) => a + c.value, 0);
        // Its own part is what the children leave.
        if (parts > n.value) {
          failures++;
          console.log("WRONG", `chain of ${m.str(f.name)}: the parts of ${n.label} are ${parts} of ${n.value}`);
        }
        n.children.forEach(walk);
      };
      walk(root);
    }
  }
  for (const t of m.templates.slice(0, 60)) await render(`#/templates/${t.name}`);
  // What a template's instances request: divided down the chains.
  {
    const F = await server.ssrLoadModule("/src/data/flame.ts");
    for (const t of m.templates.slice(0, 200)) {
      await m.readDetails([], undefined, undefined, [`template-requests-${t.name % 32}`]);
      const r = m.templateRequestsOf(t.name);
      if (!r) continue;
      const over = (n) => {
        if (n.children.reduce((a, c) => a + c.value, 0) > n.value) {
          failures++;
          console.log("WRONG", `requests of ${m.str(t.name)}: the parts of ${n.label} are more than it`);
        }
        n.children.forEach(over);
      };
      over(F.templateRequestsTree(m, t.name, r.front, r.back));
    }
  }
  for (const f of [...m.headerMap.keys()].slice(0, 40)) await render(`#/headers/${f}`);
  for (const n of [...m.passSelf(null).keys()].slice(0, 20)) {
    await render(`#/passes/${n}`);
    await render(`#/passes/${n}/units/0`);
  }
  for (const row of view.sources.file.keys().take(40)) {
    await render(`#/sources/${row}?line=1`);
    const unit = m.unitsReading(view.sources.file[row])[0];
    if (unit !== undefined) await render(`#/sources/${row}/units/${unit}`);
  }
  await m.readDetails([], undefined, undefined, ["request-lines"]);
  const lines = m.requestLines().file.length;
  for (const line of [...Array(Math.min(lines, 40)).keys(), ...(lines > 70 ? [70, lines - 1] : [])]) await render(`#/requests/${line}`);
  for (const page of ["units", "functions", "templates", "requests", "headers", "passes", "sources"]) await render(`#/${page}/999999999`, false);
  await m.readDetails(m.units, undefined, undefined, ["front-end", "header-trees", "request-lines", ...(lines > 0 ? ["line-trees-0"] : [])]);
  await checkTrees(server, m, (what) => {
    failures++;
    console.log("WRONG", what);
  });
  await checkRoutes(server, (what) => {
    failures++;
    console.log("WRONG", what);
  });
} finally {
  await server.close();
}
console.log(failures ? `${failures} problem(s) in ${pages} pages and the trees` : `${pages} pages rendered, trees add up`);
process.exit(failures ? 1 : 0);
