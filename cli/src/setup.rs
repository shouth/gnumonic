// SPDX-License-Identifier: Apache-2.0
//
// `gnumonic setup`: build the plugin for GCC installations ahead of a build.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::compiler;
use crate::plugin_cache::{self, BuildOptions};
use crate::preload;

pub struct SetupArgs {
    pub compilers: Vec<PathBuf>,
    pub host_cxx: Option<PathBuf>,
    pub force: bool,
}

/// With explicit `--compiler`s, set up exactly those and fail if any fails.
/// Otherwise set up every installation on PATH that has plugin headers, and
/// only report the others.
pub fn run(args: SetupArgs) -> Result<()> {
    let explicit = !args.compilers.is_empty();
    let installs = if explicit {
        let mut found = Vec::new();
        for driver in &args.compilers {
            match compiler::probe(driver) {
                Some(install) => found.push(install),
                None => bail!("{} is not a usable GCC driver", driver.display()),
            }
        }
        found
    } else {
        compiler::discover(&[])
    };
    if installs.is_empty() {
        bail!("no GCC installation found on PATH; pass --compiler");
    }

    let options = BuildOptions {
        host_cxx: args.host_cxx,
        force: args.force,
    };
    let mut failures = 0;
    for install in &installs {
        let label = format!("GCC {} ({})", install.version, install.target);
        if !explicit && !install.plugin_headers {
            println!("skip   {label}: no plugin headers");
            continue;
        }
        match plugin_cache::build(install, &options) {
            Ok(plugin) => println!("ready  {label}: {}", plugin.plugin_path().display()),
            Err(err) => {
                failures += 1;
                println!("failed {label}: {err:#}");
            }
        }
    }
    let library = preload::build(&installs).context("the preload library cannot be built")?;
    println!("ready  preload library: {}", library.display());
    if failures > 0 {
        bail!("{failures} installation(s) could not be set up");
    }
    Ok(())
}
