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
/// Run a build under gnumonic to record a session (in .gnumonic/), then read
/// it with `report`, `serve` or `query`.
#[derive(Parser)]
#[command(version = env!("GNUMONIC_VERSION"), args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,

    /// Directory for the new session (default: .gnumonic/<timestamp>-<pid>).
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,

    /// Whether to collect GCC's timevars (the data of -ftime-report).
    #[arg(long, value_enum, default_value_t = TimevarsMode::Auto)]
    timevars: TimevarsMode,

    /// Do not sample the C++ front end. Sampling (a timer signal every
    /// millisecond of CPU time) is what estimates parsing time by place in
    /// the source.
    #[arg(long)]
    no_sampling: bool,

    /// A compiler driver that the build uses and that is neither on PATH nor
    /// in a CMake cache (repeatable).
    #[arg(long = "compiler", value_name = "PATH")]
    compilers: Vec<PathBuf>,

    /// The build command to measure, for example `make -j8`.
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
    /// Show the directories of the build's sources and how long compiling
    /// them took.
    ///
    /// Any directory or file shown can be passed to --scope or --except of
    /// `report`, `serve` and `query`.
    Sources {
        /// The directory or file to show (default: the whole build).
        #[arg(long, value_name = "PATH")]
        scope: Option<PathBuf>,
        #[command(flatten)]
        session: SessionArg,
        /// How many levels of directories to show.
        #[arg(long, value_name = "N", default_value_t = 2)]
        depth: usize,
    },
    /// Query the session's data with SQL (see `gnumonic schema`).
    ///
    /// Start with the views: `gnumonic schema` lists them first, with the
    /// questions each one answers. Read the tables when no view answers.
    ///
    /// Notes:
    /// - Times are in nanoseconds (`_ns`). Divide by 1e9 for seconds.
    /// - Views cover only the units in scope. To look at one part of the
    ///   build, such as its tests, use --scope and --except: every view
    ///   then covers that part only. To compare parts side by side, filter
    ///   by unit_cost.source_path in SQL instead.
    /// - Most views identify files, functions and units by id. Join `files`
    ///   for a path (`files.path`); functions views already have `name`.
    ///   unit_cost has the source path and variant of each unit, and its
    ///   output directory, which tells the targets of a build apart
    ///   (filter with `output_dir like '%/MyTarget.dir%'` for CMake).
    /// - Ids of files, functions, templates, instances and passes are hashes
    ///   of what they are, so they are equal in two sessions of the same
    ///   build: compare sessions by id. Unit numbers differ between sessions;
    ///   compare units by source path and variant.
    /// - The SQL dialect is Apache DataFusion's. Some words, such as `top`,
    ///   are reserved and cannot name a table expression. For regular
    ///   expressions use regexp_match or regexp_like.
    ///
    /// Examples:
    ///   gnumonic query "select source_path, variant, wall_ns / 1e9 as s
    ///     from unit_cost order by wall_ns desc limit 10"
    ///   gnumonic query "select name, body_kind, parse_units, output_units,
    ///     repeat_ns / 1e9 as s from repeated_functions
    ///     order by repeat_ns desc limit 10"
    ///   gnumonic query --format csv --session .gnumonic/before
    ///     "select function, name, own_ns from function_cost" > before.csv
    ///   (then the same with --session .gnumonic/after, and join by function)
    #[command(verbatim_doc_comment)]
    Query {
        /// The SQL query, or - to read it from standard input.
        sql: String,
        /// The output format.
        #[arg(long, value_enum, default_value_t = gnumonic::db::query::Format::Table)]
        format: gnumonic::db::query::Format,
        #[command(flatten)]
        of: OfArgs,
    },
    /// Describe the views and tables that `gnumonic query` reads.
    ///
    /// Without names, describes all of them: first the views, with the
    /// questions each one answers, then the tables.
    Schema {
        /// Describe only these views or tables.
        #[arg(value_name = "NAME")]
        names: Vec<String>,
    },
    /// Serve the HTML report from this machine, to open in a browser. Each
    /// page queries the session when it opens.
    Serve {
        /// The port to listen on (default: any free port).
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Include configure checks: what the build system compiles to probe
        /// the compiler and the system (CMake's try_compile, for example).
        #[arg(long)]
        configure_checks: bool,
        #[command(flatten)]
        of: OfArgs,
    },
    /// Show the report of a measured build: the build as a whole, then the
    /// slowest units, headers, functions, templates and passes.
    Report {
        #[command(flatten)]
        of: OfArgs,
        /// How many rows to show in each section.
        #[arg(long, default_value_t = 10)]
        top: usize,
        /// Show only the overview: the build as a whole and what is slowest.
        #[arg(long)]
        brief: bool,
        /// Include configure checks: what the build system compiles to probe
        /// the compiler and the system (CMake's try_compile, for example).
        #[arg(long)]
        configure_checks: bool,
        /// Write an HTML report as one file that a browser can open without
        /// gnumonic. It has the overview and the top rows of each list.
        /// `gnumonic serve` shows everything, with a page for each unit,
        /// header, function and file.
        #[arg(long, conflicts_with = "brief")]
        html: bool,
        /// Where to write the report (default: standard output; with --html,
        /// <session>/report.html).
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
        /// With --html, which source text to include in the report, as the
        /// build read it: the lines of the project's files that the report
        /// refers to, or none.
        #[arg(long, value_enum, value_name = "FILES", default_value_t = SourceFiles::Project, requires = "html")]
        sources: SourceFiles,
    },
}

/// Which files a report has what is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum SourceFiles {
    /// No source text.
    None,
    /// The project's files.
    Project,
}

#[derive(clap::Args)]
struct SessionArg {
    /// The session directory (default: the latest one in ./.gnumonic).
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
    /// Only the units whose source is this file or under this directory
    /// (repeatable; see `gnumonic sources`). Use it to look at one part of
    /// the build, such as its tests: every view then covers only that part
    /// (repeated_functions, for example, counts only repetition among those
    /// units). It also redefines the project: files outside these paths,
    /// including the build's other headers, count as outside the project
    /// (this changes project_files, header_cost and the report's lists). To
    /// compare parts of one build side by side, filter units by their source
    /// in SQL instead (unit_cost.source_path).
    #[arg(long, value_name = "PATH")]
    scope: Vec<PathBuf>,
    /// Leave out the units whose source is this file or under this
    /// directory (repeatable).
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
        Some(Cmd::Schema { names }) => {
            gnumonic::db::query::describe(&names).map(|text| print!("{text}"))
        }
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
