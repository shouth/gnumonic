// SPDX-License-Identifier: Apache-2.0
//
// `gnumonic doctor`: report detected GCC installations and whether gnumonic
// can measure them.

use std::path::PathBuf;

use crate::compiler::{self, GccInstall};
use crate::embedded;
use crate::plugin_cache;

pub fn run(extra_compilers: &[PathBuf]) -> anyhow::Result<()> {
    println!("gnumonic {}", env!("CARGO_PKG_VERSION"));
    println!(
        "embedded: preload {} bytes, plugin sources {} files",
        embedded::PRELOAD_SO.len(),
        embedded::PLUGIN_SOURCES.len()
    );
    println!();

    let installs = compiler::discover(extra_compilers);
    if installs.is_empty() {
        println!("no GCC installation found (searched PATH and --compiler)");
        return Ok(());
    }

    for install in &installs {
        print_install(install);
        println!();
    }

    let ready = installs.iter().filter(|i| i.plugin_headers).count();
    println!(
        "{} installation(s) found, {} with plugin headers",
        installs.len(),
        ready
    );
    Ok(())
}

fn print_install(install: &GccInstall) {
    let kind = if install.is_native() {
        "native"
    } else {
        "cross"
    };
    println!("GCC {} ({}, {})", install.version, install.target, kind);
    let drivers: Vec<_> = install
        .drivers
        .iter()
        .map(|d| d.display().to_string())
        .collect();
    println!("  drivers  {}", drivers.join(", "));
    for (name, path) in [("cc1", &install.cc1), ("cc1plus", &install.cc1plus)] {
        match path {
            Some(p) => println!("  {name:<8} {}", p.display()),
            None => println!("  {name:<8} (not installed)"),
        }
    }
    match &install.plugin_dir {
        Some(dir) if install.plugin_headers => {
            println!("  plugin   {} [headers: ok]", dir.display())
        }
        Some(dir) => println!(
            "  plugin   {} [headers: missing] -> install the plugin development package (e.g. gcc-{}-plugin-dev)",
            dir.display(),
            install.version.split('.').next().unwrap_or("N")
        ),
        None => println!("  plugin   (no plugin directory: GCC built without plugin support?)"),
    }
    match plugin_cache::lookup(install) {
        Ok(Some(plugin)) => println!(
            "  gnumonic {} [built with {}]",
            plugin.plugin_path().display(),
            plugin.meta.built_with.display()
        ),
        Ok(None) if install.plugin_headers => {
            println!("  gnumonic (not built) -> run `gnumonic setup`")
        }
        Ok(None) => println!("  gnumonic (cannot be built without plugin headers)"),
        Err(err) => println!("  gnumonic (error: {err:#})"),
    }
}
