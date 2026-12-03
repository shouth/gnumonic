// SPDX-License-Identifier: Apache-2.0
//
// Data to develop the page with: a build of BehaviorTree.CPP measured by the
// gnumonic of this repository, in dev-data/ (not kept in git: its paths are
// this machine's). A real project, small enough to measure in a minute, with
// what every page shows: templates that request others, headers of the
// project and from outside, sources compiled more than once.
// Needs git, CMake, a C++ compiler that gnumonic measures, and the network
// once.
// Usage: node scripts/dev-data.mjs

import { execFileSync } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const web = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(web, "..");
const data = resolve(web, "dev-data");
const source = resolve(data, "BehaviorTree.CPP");
const session = resolve(data, "session");
const TAG = "4.6.2";

const run = (cmd, args, cwd) => {
  console.error(`dev-data: ${cmd} ${args.join(" ")}`);
  execFileSync(cmd, args, { cwd, stdio: "inherit" });
};

export const gnumonic = resolve(repo, "target/release/gnumonic");

/** The gnumonic of this repository, built. */
export function buildGnumonic() {
  run("cargo", ["build", "--release", "--bin", "gnumonic"], repo);
}

/** The session in dev-data, measured anew. */
export function makeSession() {
  if (!existsSync(source)) {
    run("git", ["clone", "--quiet", "--depth", "1", "--branch", TAG, "https://github.com/BehaviorTree/BehaviorTree.CPP.git", source], data);
  }
  const build = resolve(source, "build");
  rmSync(build, { recursive: true, force: true });
  const generator = (() => {
    try {
      execFileSync("ninja", ["--version"], { stdio: "ignore" });
      return ["-G", "Ninja"];
    } catch {
      return [];
    }
  })();
  run("cmake", ["-S", ".", "-B", "build", ...generator, "-DCMAKE_BUILD_TYPE=Release", "-DBTCPP_UNIT_TESTS=OFF", "-DBTCPP_EXAMPLES=ON", "-DBTCPP_GROOT_INTERFACE=OFF", "-DBTCPP_SQLITE_LOGGING=OFF"], source);
  rmSync(session, { recursive: true, force: true });
  run(gnumonic, ["--out", session, "cmake", "--build", "build"], source);
  // Its database, made now rather than when the page first asks.
  run(gnumonic, ["report", "--brief", "--session", session], source);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  buildGnumonic();
  makeSession();
  console.error(`dev-data: ${session}`);
}
