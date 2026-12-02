// SPDX-License-Identifier: Apache-2.0

use gnumonic::run::{RunArgs, TimevarsMode};
use gnumonic::scope::Scope;
use gnumonic::summary::Session;
use gnumonic::{doctor, html, limits, report, run, setup, sources, summary, view};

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
        /// What to look into (default: the build).
        path: Option<PathBuf>,
        #[command(flatten)]
        session: SessionArg,
        /// Levels of directories.
        #[arg(long, value_name = "N", default_value_t = 2)]
        depth: usize,
    },
    /// Query the session's data with SQL (see `gnumonic schema`).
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
    /// pages ask for what they show as they are opened, and you can query the
    /// data with SQL there.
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
        /// Make an HTML report: a directory with the page (index.html) and its
        /// data, which the page reads as it needs it.
        #[arg(long, conflicts_with = "brief")]
        html: bool,
        /// With --html, make one file with the data in it instead, to send
        /// or keep as one.
        #[arg(long, requires = "html")]
        standalone: bool,
        /// Where to write the report (default: the terminal; with --html, the
        /// directory <session>/report, or <session>/report.html with
        /// --standalone).
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
        /// With --html, the files whose text the report has, as the build
        /// read them, with the lines its trees tell of: none, those of the
        /// project, or all, those from outside of it (like the system's
        /// headers) too. Mind the licenses of others' files before passing
        /// a report with them on.
        #[arg(long, value_enum, value_name = "FILES", default_value_t = view::SourceFiles::Project, requires = "html")]
        sources: view::SourceFiles,
        /// How much of the session the HTML report keeps (see --help).
        #[arg(long, value_name = "[LIST=]N|all", requires = "html", long_help = limits::help())]
        limit: Vec<String>,
    },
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
    /// Only units whose source is one of these files or in one of these
    /// directories, which are the project then (see `gnumonic sources`).
    paths: Vec<PathBuf>,
    /// But not units whose source is this file or in this directory (repeatable).
    #[arg(long, value_name = "PATH")]
    exclude: Vec<PathBuf>,
    #[command(flatten)]
    session: SessionArg,
}

impl OfArgs {
    /// The session's directory, and what is read of it.
    fn load(&self, configure_checks: bool) -> anyhow::Result<(PathBuf, Session)> {
        let scope = Scope::new(&std::env::current_dir()?, &self.paths, &self.exclude)?;
        let dir = self.session.dir()?;
        let session = summary::load(&dir, scope, configure_checks)?;
        for path in session.check_scope()? {
            eprintln!("gnumonic: no compiled source is in {}", path.display());
        }
        Ok((dir, session))
    }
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
            path,
            session,
            depth,
        }) => sources_command(path.as_deref(), &session, depth),
        Some(Cmd::Query { sql, format, of }) => query_command(&of, &sql, format),
        Some(Cmd::Serve {
            port,
            configure_checks,
            of,
        }) => serve_command(&of, port, configure_checks),
        Some(Cmd::Schema) => {
            print!("{}", gnumonic::db::query::describe());
            Ok(())
        }
        Some(Cmd::Report {
            of,
            top,
            brief,
            configure_checks,
            html,
            standalone,
            out,
            sources,
            limit,
        }) => report_command(
            &of,
            top,
            brief,
            configure_checks,
            html.then_some(standalone),
            sources,
            out,
            &limit,
        ),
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
    let scope = Scope::new(&std::env::current_dir()?, &of.paths, &of.exclude)?;
    gnumonic::db::query::run(&of.session.dir()?, &scope, sql, format)
}

fn serve_command(of: &OfArgs, port: u16, configure_checks: bool) -> anyhow::Result<()> {
    let scope = Scope::new(&std::env::current_dir()?, &of.paths, &of.exclude)?;
    gnumonic::serve::run(gnumonic::serve::Args {
        session: &of.session.dir()?,
        scope,
        configure_checks,
        port,
    })
}

/// The HTML report in one file: the pages' answers asked of the session's
/// database ahead, as a policy tells (db::bake).
fn baked_report(of: &OfArgs, configure_checks: bool, out: Option<PathBuf>) -> anyhow::Result<()> {
    let dir = of.session.dir()?;
    let scope = Scope::new(&std::env::current_dir()?, &of.paths, &of.exclude)?;
    let _shown = gnumonic::progress::start("writing the report");
    let db = gnumonic::db::query::Db::open(&dir, &scope, configure_checks)?;
    gnumonic::db::report::check_scope(&db, &scope)?;
    let started = std::sync::Once::new();
    let answers = gnumonic::db::bake::bake(&db, &Default::default(), &|_, all| {
        started.call_once(|| gnumonic::progress::stage("asking", all));
        gnumonic::progress::tick();
    })?;
    gnumonic::progress::stage("writing", 0);
    let path = out.unwrap_or_else(|| dir.join("report.html"));
    let size = gnumonic::html::write_baked(&path, &answers)?;
    drop(_shown);
    eprintln!("gnumonic: wrote the HTML report ({:.1} MB)", size as f64 / 1e6);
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
    let scope = Scope::new(&std::env::current_dir()?, &of.paths, &of.exclude)?;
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

#[allow(clippy::too_many_arguments)]
fn report_command(
    of: &OfArgs,
    top: usize,
    brief: bool,
    configure_checks: bool,
    // Some with --html: whether standalone.
    html: Option<bool>,
    sources: view::SourceFiles,
    out: Option<PathBuf>,
    limit: &[String],
) -> anyhow::Result<()> {
    let limits = limits::Limits::parse(limit)?;
    let Some(standalone) = html else {
        let text = text_report(of, configure_checks, brief, top)?;
        return match out {
            Some(path) => std::fs::write(&path, text)
                .with_context(|| format!("cannot write {}", path.display())),
            None => {
                print!("{text}");
                Ok(())
            }
        };
    };
    if standalone {
        return baked_report(of, configure_checks, out);
    }
    let _shown = gnumonic::progress::start("writing the report");
    gnumonic::progress::stage("reading the records", 0);
    let (dir, session) = of.load(configure_checks)?;
    gnumonic::progress::stage("summarizing", 0);
    let summary = summary::summarize(&session);
    let (form, default) = match standalone {
        true => (html::Form::Standalone, "report.html"),
        false => (html::Form::Directory, "report"),
    };
    let path = out.unwrap_or_else(|| dir.join(default));
    // A directory is read as its pages are opened: it can keep all.
    let limits = match form {
        html::Form::Directory => limits.otherwise(limits::Limit::All),
        html::Form::Standalone => limits,
    };
    let (size, page) = html::write(&path, form, &session, &summary, &limits, sources)?;
    drop(_shown);
    eprintln!(
        "gnumonic: wrote the HTML report ({:.1} MB)",
        size as f64 / 1e6
    );
    println!("{}", page.display());
    Ok(())
}
