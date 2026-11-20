// SPDX-License-Identifier: Apache-2.0
//
// Builds libgnumonic-preload.so from ../preload so that the CLI can embed it
// with include_bytes! and extract it into the cache at run time.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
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
