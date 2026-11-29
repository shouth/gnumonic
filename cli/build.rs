// SPDX-License-Identifier: Apache-2.0
//
// Builds the HTML report's page (web/) with npm, for the CLI to embed; and
// sets the version the CLI tells (GNUMONIC_VERSION).

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    version();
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

/// The version the CLI tells, as GNUMONIC_VERSION: Cargo.toml's, or that of a
/// pre-release given in GNUMONIC_VERSION when it is built
/// (scripts/prerelease-version.sh): Cargo.toml's with a pre-release part
/// ("26.2.0-dev.12+4f0b1d0"), so that it is before the release it leads to.
fn version() {
    println!("cargo::rerun-if-env-changed=GNUMONIC_VERSION");
    let release = env::var("CARGO_PKG_VERSION").unwrap();
    let version = env::var("GNUMONIC_VERSION").unwrap_or_else(|_| release.clone());
    if version != release && !version.starts_with(&format!("{release}-")) {
        panic!(
            "GNUMONIC_VERSION {version:?} is not Cargo.toml's version {release:?} or a pre-release of it"
        );
    }
    println!("cargo::rustc-env=GNUMONIC_VERSION={version}");
}
