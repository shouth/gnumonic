// SPDX-License-Identifier: Apache-2.0
//
// The page in development, with data: `gnumonic serve` of a session answers
// what it asks, Vite serves the page and passes the questions on. The session
// is dev-data's (made first when there is none, see dev-data.mjs), or
// GNUMONIC_SESSION's. With GNUMONIC_BAKED=1 the page has the answers of a
// report in one file baked in instead, as it reads them there.
// Usage: node scripts/dev.mjs [vite's arguments]

import { execFileSync, spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { buildGnumonic, gnumonic, makeSession } from "./dev-data.mjs";

const web = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const session = resolve(process.env.GNUMONIC_SESSION ?? resolve(web, "dev-data/session"));

buildGnumonic();
if (!existsSync(session)) {
  if (process.env.GNUMONIC_SESSION) throw new Error(`no session ${session}`);
  makeSession();
}

const env = { ...process.env };
if (process.env.GNUMONIC_BAKED === "1") {
  const baked = resolve(web, "dev-data/report.html");
  execFileSync(gnumonic, ["report", "--html", "--session", session, "--out", baked], { stdio: "inherit" });
  env.GNUMONIC_BAKED_REPORT = baked;
} else {
  // It tells where it listens on its first line.
  const serve = spawn(gnumonic, ["serve", "--session", session], { stdio: ["ignore", "pipe", "inherit"] });
  process.on("exit", () => serve.kill());
  const url = await new Promise((done, failed) => {
    createInterface({ input: serve.stdout }).once("line", done);
    serve.once("exit", (code) => failed(new Error(`gnumonic serve ended (${code})`)));
  });
  env.GNUMONIC_SERVE = url.trim().replace(/\/$/, "");
}

const vite = spawn(resolve(web, "node_modules/.bin/vite"), process.argv.slice(2), { cwd: web, env, stdio: "inherit" });
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => vite.kill(signal));
vite.on("exit", (code) => process.exit(code ?? 0));
