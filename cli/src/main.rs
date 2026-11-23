// SPDX-License-Identifier: Apache-2.0

use gnumonic::run::{RunArgs, TimevarsMode};
use gnumonic::{doctor, report, run, setup, summary};

use std::ffi::OsString;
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

    /// Session directory to create (default: .gnumonic/<timestamp>-<pid>).
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,

    /// Collect GCC's timevars (-ftime-report data).
    #[arg(long, value_enum, default_value_t = TimevarsMode::Auto)]
    timevars: TimevarsMode,

    /// Compiler driver the build uses that is not on PATH or in a CMake cache
    /// (repeatable).
    #[arg(long = "compiler", value_name = "PATH")]
    compilers: Vec<PathBuf>,

    /// Do not print the report after the build.
    #[arg(long)]
    no_report: bool,

    /// Keep the plugin's per-process records (inv/*.json) after packing them
    /// into the session store.
    #[arg(long)]
    keep_records: bool,

    /// Build command to run under measurement, e.g. `make -j8`.
    #[arg(
        trailing_var_arg = true,
        allow_hyphen_values = true,
        value_name = "BUILD-COMMAND"
    )]
    build: Vec<OsString>,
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
    /// Measure what including each header costs, by compiling it alone with
    /// a recorded compiler command (experimental).
    Headers {
        /// Session directory (default: the latest in ./.gnumonic).
        session: Option<PathBuf>,
        /// Number of headers to measure, by total preprocessing time.
        #[arg(long, default_value_t = 15)]
        top: usize,
        /// Compilations per measurement; the fastest is kept.
        #[arg(long, default_value_t = 3)]
        runs: usize,
    },
    /// Write the session's data as CSV tables for other tools (DuckDB,
    /// pandas, SQLite...).
    Export {
        /// Session directory (default: the latest in ./.gnumonic).
        session: Option<PathBuf>,
        /// Directory to write units.csv, functions.csv, function_passes.csv,
        /// includes.csv, passes.csv and timevars.csv into.
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
    /// Show the report of a measured build.
    Report {
        /// Session directory (default: the latest in ./.gnumonic).
        session: Option<PathBuf>,
        /// Rows per section.
        #[arg(long, default_value_t = 10)]
        top: usize,
        /// Print the machine-readable summary (JSON) instead.
        #[arg(long)]
        json: bool,
        /// Print only the overview shown after a build.
        #[arg(long, conflicts_with = "json")]
        brief: bool,
        /// Write an HTML report (default path: <session>/report.html).
        #[arg(long, value_name = "FILE", num_args = 0..=1, conflicts_with_all = ["json", "brief"])]
        html: Option<Option<PathBuf>>,
        /// How much of the session the HTML report embeds (see --help).
        #[arg(long, value_name = "[LIST=]N|all", requires = "html", long_help = gnumonic::limits::help())]
        limit: Vec<String>,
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
        Some(Cmd::Headers { session, top, runs }) => {
            gnumonic::include_cost::run(gnumonic::include_cost::Args { session, top, runs })
        }
        Some(Cmd::Export { session, out }) => {
            gnumonic::export::run(gnumonic::export::Args { session, out })
        }
        Some(Cmd::Report {
            session,
            top,
            json,
            brief,
            html,
            limit,
        }) => report_command(session, top, json, brief, html, &limit),
        None if cli.build.is_empty() => {
            use clap::CommandFactory;
            Cli::command().print_help().ok();
            return ExitCode::from(2);
        }
        // Only returns on failure to start: it exits with the build's status.
        None => run::run(RunArgs {
            command: cli.build,
            out: cli.out,
            timevars: cli.timevars,
            compilers: cli.compilers,
            report: !cli.no_report,
            keep_records: cli.keep_records,
        })
        .map(|never| match never {}),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("gnumonic: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn report_command(
    session: Option<PathBuf>,
    top: usize,
    json: bool,
    brief: bool,
    html: Option<Option<PathBuf>>,
    limit: &[String],
) -> anyhow::Result<()> {
    let limits = gnumonic::limits::Limits::parse(limit)?;
    let dir = match session {
        Some(dir) => dir,
        None => summary::latest_session(&std::env::current_dir()?)?,
    };
    let (info, records, unreadable) = summary::load(&dir)?;
    let summary = summary::summarize(&info, &records, unreadable);
    if let Some(path) = html {
        let path = path.unwrap_or_else(|| dir.join("report.html"));
        let costs = gnumonic::include_cost::load(&dir);
        let page = gnumonic::html::render(&info, &records, &summary, &costs, &limits)?;
        gnumonic::html::write(&path, &page)?;
        eprintln!(
            "gnumonic: wrote the HTML report ({:.1} MB)",
            page.len() as f64 / 1e6
        );
        println!("{}", path.display());
    } else if json {
        println!("{}", serde_json::to_string_pretty(&summary)?);
    } else if brief {
        print!("{}", report::render_overview(&summary));
    } else {
        let options = report::Options {
            top,
            include_costs: gnumonic::include_cost::load(&dir),
        };
        print!("{}", report::render_details(&summary, &options));
        println!("\nSession: {}", dir.display());
    }
    Ok(())
}
