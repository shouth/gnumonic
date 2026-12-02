// SPDX-License-Identifier: Apache-2.0
//
// Prints the licenses of what is linked into the CLI: the crates, as cargo
// resolves them for a target, and musl. Those of Rust's standard library are in
// a file that comes with Rust (share/doc/rust/COPYRIGHT-library.html), those of
// what the HTML report's page contains in the page.
// Usage: node scripts/licenses.mjs TARGET

import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";

const target = process.argv[2];
if (!target) throw new Error("no target given");
const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", target], { maxBuffer: 1 << 28 }),
);
const packages = new Map(metadata.packages.map((p) => [p.id, p]));
const nodes = new Map(metadata.resolve.nodes.map((n) => [n.id, n]));
const own = metadata.packages.find((p) => p.name === "gnumonic");
const own_manifest = own.manifest_path;

// What it needs at run time, also the crates that only run at compile time for it.
const used = new Set();
const visit = (id) => {
  if (used.has(id)) return;
  used.add(id);
  for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) visit(d.pkg);
};
visit(own.id);
used.delete(own.id);

const licenseFilesOf = (p) => {
  const dir = dirname(p.manifest_path);
  return readdirSync(dir)
    .filter((f) => /^(licen[cs]e|copying|unlicense|notice)/i.test(f))
    .sort()
    .map((f) => join(dir, f));
};
// A crate that has none of its own: those of a crate from the same repository,
// or, of the Apache License, which names no one, its text as this project has it.
const licenseFiles = (p) => {
  const own = licenseFilesOf(p);
  if (own.length > 0) return own;
  const sibling = metadata.packages.find((o) => o !== p && o.repository === p.repository && licenseFilesOf(o).length > 0);
  if (sibling && p.repository) return licenseFilesOf(sibling);
  if (p.license === "Apache-2.0") return [join(dirname(own_manifest), "..", "LICENSE")];
  return [];
};

// Each text once, with the packages it is of.
const texts = new Map();
for (const p of [...used].map((id) => packages.get(id)).sort((a, b) => (a.name < b.name ? -1 : 1))) {
  const dir = dirname(p.manifest_path);
  const files = licenseFiles(p);
  if (files.length === 0) throw new Error(`${p.name} has no license file`);
  for (const f of files) {
    const text = readFileSync(f, "utf8").trim();
    texts.set(text, [...(texts.get(text) ?? []), `${p.name} ${p.version} (${p.license})`]);
  }
}

const musl = `musl as a whole is licensed under the following standard MIT license:

Copyright © 2005-2020 Rich Felker, et al.

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`;
if (target.endsWith("-musl")) texts.set(musl, ["musl (MIT)"]);

const line = "=".repeat(78);
console.log(`gnumonic ${own.version} contains the following software.\n`);
for (const [text, of] of texts) console.log(`${line}\n${of.join("\n")}\n\n${text}\n`);
