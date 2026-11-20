// SPDX-License-Identifier: Apache-2.0

use gnumonic::{doctor, setup};

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Measure a GCC build and find what makes it slow.
///
/// Usage: gnumonic [OPTIONS] [--] <BUILD-COMMAND>...
///        gnumonic <SUBCOMMAND>
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,

    /// Build command to run under measurement, e.g. `make -j8`.
    #[arg(
        trailing_var_arg = true,
        allow_hyphen_values = true,
        value_name = "BUILD-COMMAND"
    )]
    build: Vec<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show detected GCC installations and whether they can be measured.
    Doctor {
        /// Additional compiler driver to inspect (repeatable).
        #[arg(long = "compiler", value_name = "PATH")]
        compilers: Vec<PathBuf>,
    },
    /// Build the measurement plugin for GCC installations.
    ///
    /// Without --compiler, sets up every GCC on PATH that has plugin headers.
    Setup {
        /// Compiler driver to set up (repeatable).
        #[arg(long = "compiler", value_name = "PATH")]
        compilers: Vec<PathBuf>,
        /// C++ compiler that builds the plugin for cross compilers.
        #[arg(long, value_name = "PATH")]
        host_cxx: Option<PathBuf>,
        /// Rebuild even if the plugin is already built.
        #[arg(long)]
        force: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Some(Cmd::Doctor { compilers }) => doctor::run(&compilers),
        Some(Cmd::Setup {
            compilers,
            host_cxx,
            force,
        }) => setup::run(setup::SetupArgs {
            compilers,
            host_cxx,
            force,
        }),
        None if cli.build.is_empty() => {
            use clap::CommandFactory;
            Cli::command().print_help().ok();
            return ExitCode::from(2);
        }
        None => Err(anyhow::anyhow!(
            "running builds is not implemented yet: {}",
            cli.build.join(" ")
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("gnumonic: {err:#}");
            ExitCode::FAILURE
        }
    }
}
