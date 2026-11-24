// SPDX-License-Identifier: Apache-2.0
//
// Builds libgnumonic-preload.so from ../preload so that the CLI can embed it
// with include_bytes! and extract it into the cache at run time, and embeds the
// HTML report's page if it was built (npm run build in ../web).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Writes page.rs: an expression with the page, or None when it is not built.
fn embed_page(web: &Path, out_dir: &Path) {
    let dist = web.join("dist");
    let page = dist.join("report.html");
    // A path that does not exist would run this again every time.
    let watched = if dist.is_dir() { dist.as_path() } else { web };
    println!("cargo::rerun-if-changed={}", watched.display());
    let code = if page.is_file() {
        format!("Some(include_str!({:?}))", page.canonicalize().unwrap())
    } else {
        println!(
            "cargo::warning=the HTML report's page is not built; `gnumonic report --html` will not work \
             (npm ci && npm run build in web/)"
        );
        "None".to_owned()
    };
    fs::write(out_dir.join("page.rs"), code).unwrap();
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    embed_page(&manifest_dir.join("../web"), &out_dir);
    let preload_src = manifest_dir.join("../preload/gnumonic-preload.c");
    let plugin_src = manifest_dir.join("../plugin");

    println!("cargo::rerun-if-changed={}", preload_src.display());
    println!("cargo::rerun-if-changed={}", plugin_src.display());

    // The cc crate only produces static archives, so drive the C compiler
    // directly for the shared object, reusing cc's compiler detection.
    let compiler = cc::Build::new().get_compiler();
    let output = out_dir.join("libgnumonic-preload.so");
    let status = Command::new(compiler.path())
        .args([
            "-std=c11",
            "-O2",
            "-fPIC",
            "-shared",
            "-fvisibility=hidden",
            "-Wall",
            "-Wextra",
            "-Werror",
        ])
        .arg("-o")
        .arg(&output)
        .arg(&preload_src)
        .arg("-ldl")
        .status()
        .expect("failed to run C compiler for preload library");
    assert!(status.success(), "building libgnumonic-preload.so failed");
}
