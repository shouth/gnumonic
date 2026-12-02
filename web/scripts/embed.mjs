// SPDX-License-Identifier: Apache-2.0
//
// Makes the page the CLI embeds (report.html) of the built one (index.html):
// with the licenses of what is bundled into it. Both are in dist, or where
// GNUMONIC_PAGE_DIR says (cli/build.rs).

import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const web = dirname(dirname(fileURLToPath(import.meta.url)));
const pageDir = process.env.GNUMONIC_PAGE_DIR;
const built = pageDir ? join(pageDir, "web/index.html") : join(web, "dist/index.html");
const target = join(pageDir ?? join(web, "dist"), "report.html");
const PLACEHOLDER = "<!--GNUMONIC_DATA-->";

/** A package and what it needs at run time, as in node_modules. */
function packages(names, seen = new Map()) {
  for (const name of names) {
    if (seen.has(name)) continue;
    const dir = join(web, "node_modules", name);
    const info = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
    const file = readdirSync(dir).find((f) => /^licen[cs]e/i.test(f));
    if (!file) throw new Error(`${name} has no license file`);
    seen.set(name, { version: info.version, license: info.license, text: readFileSync(join(dir, file), "utf8").trim() });
    packages(Object.keys(info.dependencies ?? {}), seen);
  }
  return seen;
}

const own = createRequire(import.meta.url)("../package.json");
const notices = [...packages(Object.keys(own.dependencies))]
  .sort(([a], [b]) => (a < b ? -1 : 1))
  .map(([name, p]) => `${name} ${p.version} (${p.license})\n\n${p.text}`)
  .join("\n\n\n");
// "--" ends a comment in some parsers.
const comment = `<!--
gnumonic HTML report. The CLI replaces the data placeholder with a mark
that the page is served, or with the answers baked into it.

It contains the following software:

${notices.replaceAll("--", "- -").replace(/[ \t]+$/gm, "")}
-->`;

const page = readFileSync(built, "utf8");
const marker = "<!-- SPDX-License-Identifier: Apache-2.0 -->";
if (page.split(marker).length !== 2) throw new Error("the built page has no license line");
const out = page.replace(marker, () => `${marker}\n${comment}`).trimEnd() + "\n";
if (out.split(PLACEHOLDER).length !== 2) throw new Error("the built page must have the data placeholder once");
if (/(src|href)="(https?:)?\/\//.test(out)) throw new Error("the built page loads something from elsewhere");
writeFileSync(target, out);
console.log(`wrote ${target} (${Math.round(out.length / 1024)} KiB)`);
