// SPDX-License-Identifier: Apache-2.0
//
// `gnumonic <build-command>`: run a build with the preload library injected,
// so that every GCC compiler proper it starts loads the measurement plugin.
//
// The build must behave exactly as without gnumonic: same stdio, environment
// (apart from LD_PRELOAD and GNUMONIC_*), signals and exit status.

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicI32, Ordering};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::compiler::{self, GccInstall};
use crate::embedded;
use crate::plugin_cache::{self, BuildOptions};
use crate::{report, store, summary};

pub const SESSION_SCHEMA: &str = "gnumonic.session/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum TimevarsMode {
    /// GCC's timevars where they are cheap (GCC 15 and later).
    Auto,
    /// Always; roughly doubles compile time before GCC 15.
    On,
    /// Never.
    Off,
}

pub struct RunArgs {
    pub command: Vec<OsString>,
    pub out: Option<PathBuf>,
    pub timevars: TimevarsMode,
    pub compilers: Vec<PathBuf>,
    /// Print the report after the build.
    pub report: bool,
    /// Keep the plugin's per-process records after packing them.
    pub keep_records: bool,
}

#[derive(Serialize)]
struct Session<'a> {
    schema: &'a str,
    gnumonic_version: &'a str,
    command: Vec<String>,
    cwd: String,
    /// CLOCK_MONOTONIC, comparable with the plugin's timestamps.
    start_ns: u64,
    end_ns: Option<u64>,
    /// Seconds since the Unix epoch.
    started_at: u64,
    exit: Option<Exit>,
    timevars: &'a str,
    compilers: &'a [SessionCompiler],
    unmeasured_compilers: &'a [UnmeasuredCompiler],
    /// ccache appears to be in use: cache hits are not compiled, so they are
    /// not measured.
    ccache: bool,
    host: Host,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Exit {
    Code(i32),
    Signal(i32),
}

#[derive(Serialize, Clone)]
struct SessionCompiler {
    version: String,
    target: String,
    programs: Vec<PathBuf>,
    plugin: PathBuf,
}

#[derive(Serialize, Clone)]
struct UnmeasuredCompiler {
    version: String,
    target: String,
    drivers: Vec<PathBuf>,
    reason: String,
}

#[derive(Serialize)]
struct Host {
    cpus: usize,
}

/// Runs the build and exits the process with the build's status.
pub fn run(args: RunArgs) -> Result<std::convert::Infallible> {
    let Some(program) = args.command.first() else {
        bail!("no build command given");
    };
    let cwd = env::current_dir().context("cannot determine the current directory")?;

    // Compilers the build may use: PATH, --compiler, and CMake caches.
    let cmake = cmake_caches(&cwd, &args.command);
    let mut drivers = args.compilers.clone();
    drivers.extend(cmake.compilers);
    let ccache = cmake.ccache_launcher
        || ccache_on_path()
        || args
            .command
            .iter()
            .any(|a| Path::new(a).file_name().is_some_and(|n| n == "ccache"));
    let installs = compiler::discover(&drivers);

    let mut measured = Vec::new();
    let mut unmeasured = Vec::new();
    for install in &installs {
        match ensure_plugin(install) {
            Ok(entry) => measured.push(entry),
            Err(reason) => unmeasured.push(UnmeasuredCompiler {
                version: install.version.clone(),
                target: install.target.clone(),
                drivers: install.drivers.clone(),
                reason,
            }),
        }
    }
    for u in &unmeasured {
        note(&format!(
            "GCC {} ({}) will not be measured: {}",
            u.version, u.target, u.reason
        ));
    }
    if args.timevars == TimevarsMode::On
        && measured
            .iter()
            .any(|c| major(&c.version).is_some_and(|m| m < 15))
    {
        note("--timevars=on roughly doubles compile times with GCC 14 and earlier");
    }

    let session_dir = create_session_dir(&cwd, args.out.as_deref())?;
    let preload = extract_preload()?;
    let plugin_map = plugin_map(&measured)?;

    let timevars = match args.timevars {
        TimevarsMode::Auto => "auto",
        TimevarsMode::On => "on",
        TimevarsMode::Off => "off",
    };
    let mut session = Session {
        schema: SESSION_SCHEMA,
        gnumonic_version: env!("CARGO_PKG_VERSION"),
        command: args
            .command
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect(),
        cwd: cwd.to_string_lossy().into_owned(),
        start_ns: monotonic_ns(),
        end_ns: None,
        started_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        exit: None,
        timevars,
        compilers: &measured,
        unmeasured_compilers: &unmeasured,
        ccache,
        host: Host {
            cpus: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1),
        },
    };
    write_session(&session_dir, &session)?;

    let mut cmd = Command::new(program);
    cmd.args(&args.command[1..])
        .env("LD_PRELOAD", ld_preload_value(&preload))
        .env("GNUMONIC_SESSION", &session_dir)
        .env("GNUMONIC_PLUGIN_MAP", &plugin_map)
        .env("ASAN_OPTIONS", asan_options(env::var_os("ASAN_OPTIONS")));
    match args.timevars {
        TimevarsMode::Auto => cmd.env_remove("GNUMONIC_PLUGIN_ARGS"),
        TimevarsMode::On => cmd.env("GNUMONIC_PLUGIN_ARGS", "timevars=1"),
        TimevarsMode::Off => cmd.env("GNUMONIC_PLUGIN_ARGS", "timevars=0"),
    };

    let status = match spawn_and_wait(&mut cmd) {
        Ok(status) => status,
        Err(err) => {
            // Exit like a shell that cannot run the command.
            note(&format!("cannot run {}: {err}", program.to_string_lossy()));
            fs::remove_dir_all(&session_dir).ok();
            let code = match err.kind() {
                std::io::ErrorKind::NotFound => 127,
                _ => 126,
            };
            std::process::exit(code);
        }
    };

    session.end_ns = Some(monotonic_ns());
    session.exit = Some(match (status.code(), status.signal()) {
        (Some(code), _) => Exit::Code(code),
        (None, Some(sig)) => Exit::Signal(sig),
        (None, None) => Exit::Code(1),
    });
    if let Err(err) = write_session(&session_dir, &session) {
        note(&format!("{err:#}"));
    }

    // Pack the records, then report on stderr (keeping the build's stdout
    // clean). Neither may change the exit status.
    let overview = finish_session(&session_dir, args.keep_records);
    if args.report {
        match overview {
            Ok(Some(text)) => {
                eprintln!();
                eprint!("{text}");
            }
            // Nothing compiled (e.g. up to date): a one-line hint instead.
            Ok(None) if ccache => note(
                "no compiler runs were recorded; ccache may have served every unit from its \
                 cache (CCACHE_DISABLE=1 measures every unit)",
            ),
            Ok(None) => note(
                "no compiler runs were recorded (nothing to compile, a GCC not found by \
                 gnumonic, or an environment that does not reach the compiler)",
            ),
            Err(err) => note(&format!("cannot summarize the session: {err:#}")),
        }
    }
    note(&format!(
        "session saved in {} (show again with `gnumonic report`)",
        display_relative(&session_dir, &cwd)
    ));

    exit_like(status)
}

/// Pack the plugin's records into the session store (removing the packed
/// records unless asked to keep them), and render the overview.
fn finish_session(dir: &Path, keep_records: bool) -> Result<Option<String>> {
    let (session, records, unreadable) = summary::load(dir)?;
    store::write(dir, &records, &unreadable)?;
    if !keep_records {
        remove_packed_records(dir, &unreadable);
    }
    let summary = summary::summarize(&session, &records, unreadable);
    if summary.build.compiler_runs == 0 && summary.unreadable_records.is_empty() {
        return Ok(None);
    }
    Ok(Some(report::render_overview(&summary)))
}

/// Remove inv/ after packing, except records that could not be read.
fn remove_packed_records(dir: &Path, unreadable: &[PathBuf]) {
    let inv = dir.join("inv");
    let Ok(entries) = fs::read_dir(&inv) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !unreadable.contains(&path) {
            fs::remove_file(&path).ok();
        }
    }
    fs::remove_dir(&inv).ok();
}

fn note(message: &str) {
    eprintln!("gnumonic: {message}");
}

fn major(version: &str) -> Option<u32> {
    version.split('.').next()?.parse().ok()
}

fn ensure_plugin(install: &GccInstall) -> std::result::Result<SessionCompiler, String> {
    if !install.plugin_headers {
        return Err(match &install.plugin_dir {
            Some(_) => format!(
                "plugin headers are not installed (e.g. gcc-{}-plugin-dev)",
                major(&install.version).unwrap_or(0)
            ),
            None => "GCC was built without plugin support".to_owned(),
        });
    }
    let plugin = match plugin_cache::lookup(install) {
        Ok(Some(plugin)) => plugin,
        Ok(None) => {
            note(&format!(
                "building the plugin for GCC {} ({})",
                install.version, install.target
            ));
            plugin_cache::build(install, &BuildOptions::default()).map_err(|e| format!("{e:#}"))?
        }
        Err(e) => return Err(format!("{e:#}")),
    };
    let mut programs: Vec<PathBuf> = [&install.cc1, &install.cc1plus]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    if let Some(dir) = programs.first().and_then(|p| p.parent()) {
        let lto1 = dir.join("lto1");
        if lto1.is_file() {
            programs.push(lto1);
        }
    }
    Ok(SessionCompiler {
        version: install.version.clone(),
        target: install.target.clone(),
        programs,
        plugin: plugin.plugin_path(),
    })
}

/// GNUMONIC_PLUGIN_MAP: "<dev>:<ino>:<plugin>" per compiler proper.
fn plugin_map(compilers: &[SessionCompiler]) -> Result<String> {
    let mut lines = BTreeSet::new();
    for compiler in compilers {
        for program in &compiler.programs {
            let meta = fs::metadata(program)
                .with_context(|| format!("cannot stat {}", program.display()))?;
            lines.insert(format!(
                "{}:{}:{}",
                meta.dev(),
                meta.ino(),
                compiler.plugin.display()
            ));
        }
    }
    Ok(lines.into_iter().collect::<Vec<_>>().join("\n"))
}

struct CmakeCaches {
    compilers: Vec<PathBuf>,
    ccache_launcher: bool,
}

/// Compilers (and whether ccache is the compiler launcher) recorded in
/// CMakeCache.txt of the current directory and of directories named by
/// `-C DIR`, `--build DIR` or `-B DIR`.
fn cmake_caches(cwd: &Path, command: &[OsString]) -> CmakeCaches {
    let mut dirs = vec![cwd.to_path_buf()];
    for pair in command.windows(2) {
        if ["-C", "--build", "-B"].iter().any(|f| pair[0] == **f) {
            dirs.push(cwd.join(&pair[1]));
        }
    }
    let mut found = Vec::new();
    let mut ccache_launcher = false;
    for dir in dirs {
        let Ok(text) = fs::read_to_string(dir.join("CMakeCache.txt")) else {
            continue;
        };
        for line in text.lines() {
            for var in ["CMAKE_C_COMPILER_LAUNCHER:", "CMAKE_CXX_COMPILER_LAUNCHER:"] {
                if let Some(rest) = line.strip_prefix(var)
                    && rest.contains("ccache")
                {
                    ccache_launcher = true;
                }
            }
            for var in ["CMAKE_C_COMPILER:", "CMAKE_CXX_COMPILER:"] {
                if let Some(rest) = line.strip_prefix(var)
                    && let Some((_, path)) = rest.split_once('=')
                    && !path.is_empty()
                {
                    found.push(PathBuf::from(path));
                }
            }
        }
    }
    CmakeCaches {
        compilers: found,
        ccache_launcher,
    }
}

/// Whether the first gcc/g++/cc/c++ on PATH is a ccache masquerade link.
fn ccache_on_path() -> bool {
    let Some(path) = env::var_os("PATH") else {
        return false;
    };
    ["gcc", "g++", "cc", "c++"].iter().any(|name| {
        env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
            .and_then(|p| fs::canonicalize(p).ok())
            .is_some_and(|real| real.file_name().is_some_and(|n| n == "ccache"))
    })
}

fn create_session_dir(cwd: &Path, out: Option<&Path>) -> Result<PathBuf> {
    let dir = match out {
        Some(dir) => cwd.join(dir),
        None => {
            let root = cwd.join(".gnumonic");
            fs::create_dir_all(&root)
                .with_context(|| format!("cannot create {}", root.display()))?;
            // Keep sessions out of version control without touching the
            // project's own ignore files.
            let ignore = root.join(".gitignore");
            if !ignore.exists() {
                fs::write(&ignore, "*\n").ok();
            }
            root.join(format!("{}-{}", local_timestamp(), std::process::id()))
        }
    };
    if dir.exists() && fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) {
        bail!("output directory {} is not empty", dir.display());
    }
    fs::create_dir_all(dir.join("inv"))
        .with_context(|| format!("cannot create {}", dir.display()))?;
    Ok(dir)
}

fn write_session(dir: &Path, session: &Session) -> Result<()> {
    let path = dir.join("session.json");
    let tmp = dir.join("session.json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(session)?)
        .with_context(|| format!("cannot write {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

/// Write the embedded preload library into the cache, named by its hash so
/// that different gnumonic versions never overwrite each other's library while
/// a build is using it.
fn extract_preload() -> Result<PathBuf> {
    let digest = Sha256::digest(embedded::PRELOAD_SO);
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    let dir = plugin_cache::cache_root()?.join("preload").join(hex);
    let path = dir.join("libgnumonic-preload.so");
    if fs::read(&path).is_ok_and(|data| data == embedded::PRELOAD_SO) {
        return Ok(path);
    }
    fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let tmp = dir.join(format!(".tmp-{}", std::process::id()));
    fs::write(&tmp, embedded::PRELOAD_SO)
        .with_context(|| format!("cannot write {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(path)
}

/// AddressSanitizer aborts a program when its runtime is not the first library
/// loaded, which LD_PRELOAD breaks. Turn that check off (keeping every other
/// option, and an explicit choice of the user) so that sanitized programs run
/// during the build keep working; error detection is unaffected.
fn asan_options(existing: Option<OsString>) -> OsString {
    const OPTION: &str = "verify_asan_link_order=0";
    match existing {
        Some(value) if value.to_string_lossy().contains("verify_asan_link_order") => value,
        Some(value) if !value.is_empty() => {
            let mut value = value;
            value.push(":");
            value.push(OPTION);
            value
        }
        _ => OsString::from(OPTION),
    }
}

/// Prepend the preload library to an existing LD_PRELOAD.
fn ld_preload_value(preload: &Path) -> OsString {
    let mut value = preload.as_os_str().to_owned();
    if let Some(existing) = env::var_os("LD_PRELOAD").filter(|v| !v.is_empty()) {
        value.push(":");
        value.push(existing);
    }
    value
}

fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: valid pointer to a timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

fn local_timestamp() -> String {
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    // SAFETY: tm is plain data; localtime_r fills it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

fn display_relative(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.display().to_string())
}

// ---------------------------------------------------------------------------
// Process supervision

static CHILD: AtomicI32 = AtomicI32::new(0);

extern "C" fn forward_signal(sig: libc::c_int) {
    let pid = CHILD.load(Ordering::SeqCst);
    if pid > 0 {
        // SAFETY: kill is async-signal-safe.
        unsafe { libc::kill(pid, sig) };
    }
}

/// Start the build and wait for it.
///
/// Terminal-generated SIGINT/SIGQUIT already reach the whole foreground
/// process group, so gnumonic ignores them (to finish its bookkeeping) instead
/// of forwarding. SIGTERM and SIGHUP are sent to gnumonic alone, so they are
/// forwarded. Dispositions are changed only after the spawn: ignored signals
/// would otherwise be inherited by the build.
fn spawn_and_wait(cmd: &mut Command) -> std::io::Result<ExitStatus> {
    let mut child = cmd.spawn()?;
    CHILD.store(child.id() as i32, Ordering::SeqCst);
    // SAFETY: installing simple handlers; forward_signal is async-signal-safe.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGQUIT, libc::SIG_IGN);
        libc::signal(
            libc::SIGTERM,
            forward_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGHUP,
            forward_signal as *const () as libc::sighandler_t,
        );
    }
    child.wait()
}

/// Exit with the same status as the build: its exit code, or by re-raising the
/// signal that killed it.
fn exit_like(status: ExitStatus) -> Result<std::convert::Infallible> {
    if let Some(sig) = status.signal() {
        // SAFETY: plain libc calls. Core dumps are disabled so that
        // re-raising e.g. SIGSEGV does not leave a core file of gnumonic.
        unsafe {
            let no_core = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            libc::setrlimit(libc::RLIMIT_CORE, &no_core);
            // A piped core_pattern ignores RLIMIT_CORE; this does not.
            libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
            libc::signal(sig, libc::SIG_DFL);
            libc::raise(sig);
        }
        // Not terminated (e.g. a stopping or ignored signal): mimic the shell.
        std::process::exit(128 + sig);
    }
    std::process::exit(status.code().unwrap_or(1));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asan_options_are_extended() {
        assert_eq!(asan_options(None), "verify_asan_link_order=0");
        assert_eq!(asan_options(Some("".into())), "verify_asan_link_order=0");
        assert_eq!(
            asan_options(Some("detect_leaks=0".into())),
            "detect_leaks=0:verify_asan_link_order=0"
        );
        assert_eq!(
            asan_options(Some("verify_asan_link_order=1".into())),
            "verify_asan_link_order=1"
        );
    }
}
