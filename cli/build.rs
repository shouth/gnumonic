// SPDX-License-Identifier: Apache-2.0
//
// Builds the HTML report's page (web/) with npm, for the CLI to embed.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let web = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../web");
    for source in [
        "src",
        "scripts/embed.mjs",
        "index.html",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
        "vite.config.ts",
    ] {
        println!("cargo::rerun-if-changed={}", web.join(source).display());
    }
    if !packages_are_installed(&web) {
        npm(&web, &["ci"]);
    }
    npm(&web, &["run", "build"]);
}

/// npm writes the hidden lock file last.
fn packages_are_installed(web: &Path) -> bool {
    let modified = |file: &str| web.join(file).metadata().and_then(|m| m.modified()).ok();
    modified("node_modules/.package-lock.json") >= modified("package-lock.json")
}

fn npm(web: &Path, args: &[&str]) {
    let what = format!("npm {}", args.join(" "));
    let out = Command::new("npm")
        .args(args)
        .current_dir(web)
        // Where the page goes: this build's own place, not dist/.
        .env("GNUMONIC_PAGE_DIR", env::var("OUT_DIR").unwrap())
        .output()
        .unwrap_or_else(|err| panic!("cannot run `{what}` (Node.js is needed): {err}"));
    assert!(
        out.status.success(),
        "`{what}` in web/ failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
