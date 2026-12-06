// SPDX-License-Identifier: Apache-2.0

use gnumonic::run::{RunArgs, TimevarsMode};
use gnumonic::scope::Scope;
use gnumonic::{doctor, report, run, setup, sources, summary};

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::{Parser, Subcommand};

/// Measure a GCC build and find what makes it slow.
///
/// Usage: gnumonic [OPTIONS] [--] <BUILD-COMMAND>...
///        gnumonic <SUBCOMMAND>
#[derive(Parser)]
#[command(version = env!("GNUMONIC_VERSION"), args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,

    /// Session directory to create (default: .gnumonic/<timestamp>-<pid>).
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,

    /// Collect GCC's timevars (-ftime-report data).
    #[arg(long, value_enum, default_value_t = TimevarsMode::Auto)]
    timevars: TimevarsMode,

    /// Do not sample the C++ front end (by a timer's signal, every millisecond).
    #[arg(long)]
    no_sampling: bool,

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
    /// Show where the sources of a measured build are, and what compiling them
    /// took.
    ///
    /// What is shown can be given to `gnumonic report`.
    Sources {
        /// What to look into: a file or directory (default: the build).
        #[arg(long, value_name = "PATH")]
        scope: Option<PathBuf>,
        #[command(flatten)]
        session: SessionArg,
        /// Levels of directories.
        #[arg(long, value_name = "N", default_value_t = 2)]
        depth: usize,
    },
    /// Query the session's data with SQL (see `gnumonic schema`).
    ///
    /// The SQL is run by Apache DataFusion.
    ///
    /// Example: gnumonic query "select name, own_ns, units from function_cost
    /// order by own_ns desc limit 10"
    Query {
        /// The query; - reads it from the standard input.
        sql: String,
        /// How to write the result.
        #[arg(long, value_enum, default_value_t = gnumonic::db::query::Format::Table)]
        format: gnumonic::db::query::Format,
        #[command(flatten)]
        of: OfArgs,
    },
    /// Describe the tables and views that `gnumonic query` reads.
    Schema,
    /// Serve the HTML report from this machine, to open in a browser: its
    /// pages ask for what they show as they are opened.
    Serve {
        /// The port to listen on (default: any free one).
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Include what the build system compiled to find out about the
        /// compiler and the system (CMake's try_compile, say).
        #[arg(long)]
        configure_checks: bool,
        #[command(flatten)]
        of: OfArgs,
    },
    /// Show the report of a measured build.
    Report {
        #[command(flatten)]
        of: OfArgs,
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
        /// Make an HTML report in one file, to read in a browser alone: the
        /// overview of the build, and the largest rows of each list.
        /// `gnumonic serve` shows all, with the pages of each unit, header,
        /// function and file.
        #[arg(long, conflicts_with = "brief")]
        html: bool,
        /// Where to write the report (default: the terminal; with --html,
        /// <session>/report.html).
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
        /// With --html, whether the report tells what is written on the lines
        /// it tells of, as the build read them: on those of the project's
        /// files, or none.
        #[arg(long, value_enum, value_name = "FILES", default_value_t = SourceFiles::Project, requires = "html")]
        sources: SourceFiles,
    },
}

/// Which files a report has what is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum SourceFiles {
    /// None: the report tells no line's text either.
    None,
    /// Those of the project.
    Project,
}

#[derive(clap::Args)]
struct SessionArg {
    /// Session directory (default: the latest in ./.gnumonic).
    #[arg(long, value_name = "DIR")]
    session: Option<PathBuf>,
}

impl SessionArg {
    fn dir(&self) -> anyhow::Result<PathBuf> {
        match &self.session {
            Some(dir) => Ok(dir.clone()),
            None => summary::latest_session(&std::env::current_dir()?),
        }
    }
}

/// What of a session.
#[derive(clap::Args)]
struct OfArgs {
    /// What it is of: only units whose source is this file or in this
    /// directory (repeatable; see `gnumonic sources`). That part of the
    /// build is the project then: files elsewhere, the build's other headers
    /// too, are from outside of it (project_files, header_cost and the lists
    /// change with it). To compare parts of one build, filter units by their
    /// source in SQL instead.
    #[arg(long, value_name = "PATH")]
    scope: Vec<PathBuf>,
    /// But not units whose source is this file or in this directory
    /// (repeatable).
    #[arg(long, value_name = "PATH")]
    except: Vec<PathBuf>,
    #[command(flatten)]
    session: SessionArg,
}

// musl's allocator makes queries two to three times slower.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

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
        Some(Cmd::Sources {
            scope,
            session,
            depth,
        }) => sources_command(scope.as_deref(), &session, depth),
        Some(Cmd::Query { sql, format, of }) => query_command(&of, &sql, format),
        Some(Cmd::Serve {
            port,
            configure_checks,
            of,
        }) => serve_command(&of, port, configure_checks),
        Some(Cmd::Schema) => gnumonic::db::query::describe().map(|text| print!("{text}")),
        Some(Cmd::Report {
            of,
            top,
            brief,
            configure_checks,
            html,
            out,
            sources,
        }) => match html {
            true => baked_report(&of, configure_checks, sources, out),
            false => report_command(&of, top, brief, configure_checks, out),
        },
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
            sampling: !cli.no_sampling,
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

fn query_command(
    of: &OfArgs,
    sql: &str,
    format: gnumonic::db::query::Format,
) -> anyhow::Result<()> {
    let scope = Scope::new(&std::env::current_dir()?, &of.scope, &of.except)?;
    gnumonic::db::query::run(&of.session.dir()?, &scope, sql, format)
}

fn serve_command(of: &OfArgs, port: u16, configure_checks: bool) -> anyhow::Result<()> {
    let scope = Scope::new(&std::env::current_dir()?, &of.scope, &of.except)?;
    gnumonic::serve::run(gnumonic::serve::Args {
        session: &of.session.dir()?,
        scope,
        configure_checks,
        port,
    })
}

/// The HTML report in one file: the pages' answers asked of the session's
/// database ahead, as a policy tells (db::bake).
fn baked_report(
    of: &OfArgs,
    configure_checks: bool,
    sources: SourceFiles,
    out: Option<PathBuf>,
) -> anyhow::Result<()> {
    let dir = of.session.dir()?;
    let scope = Scope::new(&std::env::current_dir()?, &of.scope, &of.except)?;
    let _shown = gnumonic::progress::start("writing the report");
    let db = gnumonic::db::query::Db::open(&dir, &scope, configure_checks)?;
    gnumonic::db::report::check_scope(&db, &scope)?;
    let policy = gnumonic::db::bake::Policy::default();
    if sources == SourceFiles::None {
        db.without_source_text()?;
    }
    let started = std::sync::Once::new();
    let answers = gnumonic::db::bake::bake(&db, &policy, &|_, all| {
        started.call_once(|| gnumonic::progress::stage("asking", all));
        gnumonic::progress::tick();
    })?;
    gnumonic::progress::stage("writing", 0);
    let path = out.unwrap_or_else(|| dir.join("report.html"));
    let size = gnumonic::html::write_baked(&path, &answers)?;
    drop(_shown);
    eprintln!(
        "gnumonic: wrote the HTML report ({:.1} MB)",
        size as f64 / 1e6
    );
    println!("{}", path.display());
    Ok(())
}

/// The text report, of the session's database.
fn text_report(
    of: &OfArgs,
    configure_checks: bool,
    brief: bool,
    top: usize,
) -> anyhow::Result<String> {
    let dir = of.session.dir()?;
    let scope = Scope::new(&std::env::current_dir()?, &of.scope, &of.except)?;
    let db = gnumonic::db::query::Db::open(&dir, &scope, configure_checks)?;
    gnumonic::db::report::check_scope(&db, &scope)?;
    let rows = if brief { 5 } else { top.max(1) };
    let data = gnumonic::db::report::data(&db, scope.named(), rows)?;
    Ok(match brief {
        true => report::render_overview(&data),
        false => format!(
            "{}\nSession: {}\n",
            report::render_details(&data, top),
            dir.display()
        ),
    })
}

fn sources_command(
    path: Option<&std::path::Path>,
    session: &SessionArg,
    depth: usize,
) -> anyhow::Result<()> {
    let session = summary::load_heads(&session.dir()?)?;
    let cwd = std::env::current_dir()?;
    print!("{}", sources::render(&session, &cwd, path, depth)?);
    Ok(())
}

/// The text report, to the terminal or a file.
fn report_command(
    of: &OfArgs,
    top: usize,
    brief: bool,
    configure_checks: bool,
    out: Option<PathBuf>,
) -> anyhow::Result<()> {
    let text = text_report(of, configure_checks, brief, top)?;
    match out {
        Some(path) => {
            std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))
        }
        None => {
            print!("{text}");
            Ok(())
        }
    }
}
