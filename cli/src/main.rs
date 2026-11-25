// SPDX-License-Identifier: Apache-2.0

use gnumonic::checks::{self, LeftOut};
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
    /// Write the session's data as CSV tables for other tools (DuckDB,
    /// pandas, SQLite...).
    Export {
        /// Session directory (default: the latest in ./.gnumonic).
        session: Option<PathBuf>,
        /// Directory to write the tables (units.csv, functions.csv, ...) into.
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
        /// Print only the overview: the build as a whole and what is slowest.
        #[arg(long)]
        brief: bool,
        /// Include what the build system compiled to find out about the
        /// compiler and the system (CMake's try_compile, say).
        #[arg(long)]
        configure_checks: bool,
        /// Write an HTML report (default path: <session>/report.html).
        #[arg(long, value_name = "FILE", num_args = 0..=1, conflicts_with = "brief")]
        html: Option<Option<PathBuf>>,
        /// How much of the session the HTML report embeds (see --help).
        #[arg(long, value_name = "[LIST=]N|all", requires = "html", long_help = gnumonic::limits::help())]
        limit: Vec<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.command.is_some() {
        // End quietly when nobody reads the output any more (`| head`).
        // SAFETY: nothing else runs yet.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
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
        Some(Cmd::Export { session, out }) => {
            gnumonic::export::run(gnumonic::export::Args { session, out })
        }
        Some(Cmd::Report {
            session,
            top,
            brief,
            configure_checks,
            html,
            limit,
        }) => report_command(session, top, brief, configure_checks, html, &limit),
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
    brief: bool,
    configure_checks: bool,
    html: Option<Option<PathBuf>>,
    limit: &[String],
) -> anyhow::Result<()> {
    let limits = gnumonic::limits::Limits::parse(limit)?;
    let dir = match session {
        Some(dir) => dir,
        None => summary::latest_session(&std::env::current_dir()?)?,
    };
    let (info, mut records, unreadable) = summary::load(&dir)?;
    let left_out = match configure_checks {
        true => LeftOut::default(),
        false => checks::leave_out(&mut records),
    };
    let summary = summary::summarize(&info, &records, left_out, unreadable);
    if let Some(path) = html {
        let path = path.unwrap_or_else(|| dir.join("report.html"));
        let size = gnumonic::html::write(&path, &info, &records, &summary, &limits)?;
        eprintln!(
            "gnumonic: wrote the HTML report ({:.1} MB)",
            size as f64 / 1e6
        );
        println!("{}", path.display());
    } else if brief {
        print!("{}", report::render_overview(&summary));
    } else {
        print!("{}", report::render_details(&summary, top));
        println!("\nSession: {}", dir.display());
    }
    Ok(())
}
