// SPDX-License-Identifier: Apache-2.0
//
// Aggregation of a session: the build as a whole, translation units ranked by
// cost, and where compile time goes across the build.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::causes::{self, Causes};
use crate::functions::{self, Functions};
use crate::invocation::{Invocation, Phase};

pub const SUMMARY_SCHEMA: &str = "gnumonic.summary/1";

/// What the CLI records about the build itself (session.json).
#[derive(Debug, Clone, Deserialize)]
pub struct SessionInfo {
    pub command: Vec<String>,
    pub cwd: String,
    pub start_ns: u64,
    pub end_ns: Option<u64>,
    pub exit: Option<SessionExit>,
    pub timevars: String,
    #[serde(default)]
    pub unmeasured_compilers: Vec<UnmeasuredCompiler>,
    #[serde(default)]
    pub ccache: bool,
    pub host: SessionHost,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionExit {
    Code(i32),
    Signal(i32),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnmeasuredCompiler {
    pub version: String,
    pub target: String,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SessionHost {
    pub cpus: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub schema: &'static str,
    pub command: Vec<String>,
    /// Paths below this directory are shown relative to it: the deepest
    /// directory containing every unit's source (or the build's directory).
    pub project_root: PathBuf,
    pub exit: Option<SessionExit>,
    pub build: BuildStats,
    pub units: Vec<UnitStats>,
    pub phases: Vec<Share>,
    pub passes: Vec<PassTotal>,
    /// GCC timevars summed over the units that reported them. Categories
    /// overlap (e.g. name lookup happens during template instantiation).
    pub timevars: Vec<TimevarTotal>,
    pub timevar_units: usize,
    /// Every function, template and defining file by optimization time.
    pub functions: Functions,
    /// Experimental: headers and templates shared across units.
    pub causes: Causes,
    pub unmeasured_compilers: Vec<UnmeasuredCompiler>,
    /// ccache appears to be in use: units served from its cache were not
    /// compiled and are missing.
    pub ccache: bool,
    /// Records that could not be read (e.g. truncated by a crash).
    pub unreadable_records: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BuildStats {
    /// Wall time of the whole build command.
    pub wall_ns: u64,
    pub cpus: usize,
    pub compiler_runs: usize,
    pub failed_runs: usize,
    /// Sum of compiler process wall times.
    pub compiler_wall_ns: u64,
    /// Sum of compiler process CPU (user + system) times.
    pub compiler_cpu_ns: u64,
    /// Time spent in GCC's garbage collector, summed over compiler processes.
    pub gc_ns: u64,
    /// Time during which at least one compiler process was running.
    pub compiler_busy_ns: u64,
    /// Average number of compiler processes running while any was running.
    pub average_parallelism: f64,
    pub max_parallelism: usize,
    /// Largest peak RSS of a single compiler process.
    pub max_peak_rss_bytes: u64,
    /// Largest sum of the peak RSS of compiler processes running at the same
    /// time. An upper bound: their peaks need not coincide.
    pub max_concurrent_rss_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnitStats {
    /// Index of the unit's record in the session.
    pub index: usize,
    /// Main input, relative to the project root when possible.
    pub source: String,
    /// When the same source is compiled more than once (e.g. for several
    /// language standards), the arguments that distinguish this compile.
    pub variant: Option<String>,
    pub frontend: String,
    pub wall_ns: u64,
    pub cpu_ns: u64,
    /// Estimated share of the build's wall time: the unit's running time with
    /// each instant divided among the compiler processes running then.
    pub attributed_ns: u64,
    pub peak_rss_bytes: u64,
    pub gc_ns: u64,
    pub phases: Vec<(String, u64)>,
    pub top_pass: Option<(String, u64)>,
    pub errors: bool,
    pub start_ns: u64,
    pub end_ns: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Share {
    pub name: String,
    pub ns: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PassTotal {
    pub name: String,
    pub kind: String,
    pub list: String,
    pub self_ns: u64,
    pub count: u64,
    pub units: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TimevarTotal {
    pub name: String,
    pub wall_ns: u64,
    pub ggc_bytes: u64,
    pub units: usize,
}

/// Load a session directory: session.json and every record in inv/.
/// Load a session: session.json and its records, from the packed store when
/// the session has been packed, otherwise from the plugin's records in inv/.
pub fn load(dir: &Path) -> Result<(SessionInfo, Vec<Invocation>, Vec<PathBuf>)> {
    let path = dir.join("session.json");
    let session: SessionInfo = serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("invalid {}", path.display()))?;
    if crate::store::exists(dir) {
        let (records, unreadable) = crate::store::read(dir)?;
        return Ok((session, records, unreadable));
    }

    let mut records = Vec::new();
    let mut unreadable = Vec::new();
    let inv = dir.join("inv");
    let mut paths: Vec<PathBuf> = fs::read_dir(&inv)
        .with_context(|| format!("cannot read {}", inv.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| is_record(p))
        .collect();
    paths.sort();
    for path in paths {
        match Invocation::read(&path) {
            Ok(record) => records.push(record),
            Err(_) => unreadable.push(path),
        }
    }
    Ok((session, records, unreadable))
}

pub fn summarize(
    session: &SessionInfo,
    records: &[Invocation],
    unreadable: Vec<PathBuf>,
) -> Summary {
    let root = project_root(records, Path::new(&session.cwd));
    let cwd = root.as_path();
    let end_ns = session
        .end_ns
        .or_else(|| records.iter().map(|r| r.time.end_ns).max())
        .unwrap_or(session.start_ns);

    let sweep = sweep(records);
    let share_factor: Vec<f64> = records
        .iter()
        .enumerate()
        .map(|(i, r)| match r.time.wall_ns() {
            0 => 0.0,
            wall => sweep.attributed[i] as f64 / wall as f64,
        })
        .collect();
    let causes = causes::analyze(records, cwd);

    let mut units: Vec<UnitStats> = records
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let top_pass = r
                .passes_by_name()
                .into_iter()
                .max_by_key(|p| p.self_ns)
                .filter(|p| p.self_ns > 0)
                .map(|p| (p.name.clone(), p.self_ns));
            UnitStats {
                index: i,
                source: source_name(r, cwd),
                variant: None,
                frontend: r.gcc.frontend.clone().unwrap_or_default(),
                wall_ns: r.time.wall_ns(),
                cpu_ns: r.time.user_ns + r.time.sys_ns,
                attributed_ns: sweep.attributed[i],
                peak_rss_bytes: r.memory.peak_rss_bytes,
                gc_ns: r.gc.wall_ns,
                phases: r
                    .phases()
                    .into_iter()
                    .map(|(p, ns)| (p.name().to_owned(), ns))
                    .collect(),
                top_pass,
                errors: r.status.errors,
                start_ns: r.time.start_ns,
                end_ns: r.time.end_ns,
            }
        })
        .collect();
    let sources: Vec<String> = units.iter().map(|u| u.source.clone()).collect();
    for (u, v) in units.iter_mut().zip(variant_labels(&sources, records, cwd)) {
        u.variant = v;
    }
    units.sort_by_key(|u| std::cmp::Reverse(u.wall_ns));

    let mut phase_totals: HashMap<Phase, u64> = HashMap::new();
    for r in records {
        for (phase, ns) in r.phases() {
            *phase_totals.entry(phase).or_default() += ns;
        }
    }
    let phases = Phase::ALL
        .iter()
        .map(|p| Share {
            name: p.name().to_owned(),
            ns: phase_totals.get(p).copied().unwrap_or(0),
        })
        .collect();

    let mut passes: HashMap<(String, String), PassTotal> = HashMap::new();
    for r in records {
        for p in &r.passes_by_name() {
            let entry = passes
                .entry((p.name.clone(), p.kind.clone()))
                .or_insert_with(|| PassTotal {
                    name: p.name.clone(),
                    kind: p.kind.clone(),
                    list: p.list.clone(),
                    self_ns: 0,
                    count: 0,
                    units: 0,
                });
            entry.self_ns += p.self_ns;
            entry.count += p.count;
            entry.units += 1;
        }
    }
    let mut passes: Vec<PassTotal> = passes.into_values().collect();
    passes.sort_by(|a, b| b.self_ns.cmp(&a.self_ns).then(a.name.cmp(&b.name)));

    let mut timevars: HashMap<String, TimevarTotal> = HashMap::new();
    let mut timevar_units = 0;
    for r in records {
        let Ok(tv) = r.timevars() else { continue };
        if tv.is_empty() {
            continue;
        }
        timevar_units += 1;
        for t in tv {
            if t.name == "TOTAL" || t.name.starts_with("phase ") {
                continue;
            }
            let entry = timevars
                .entry(t.name.clone())
                .or_insert_with(|| TimevarTotal {
                    name: t.name.clone(),
                    wall_ns: 0,
                    ggc_bytes: 0,
                    units: 0,
                });
            entry.wall_ns += t.wall_ns;
            entry.ggc_bytes += t.ggc_bytes;
            entry.units += 1;
        }
    }
    let mut timevars: Vec<TimevarTotal> = timevars.into_values().collect();
    timevars.sort_by(|a, b| b.wall_ns.cmp(&a.wall_ns).then(a.name.cmp(&b.name)));

    let functions = functions::analyze(records, cwd, &share_factor);

    let compiler_wall_ns: u64 = records.iter().map(|r| r.time.wall_ns()).sum();
    let build = BuildStats {
        wall_ns: end_ns.saturating_sub(session.start_ns),
        cpus: session.host.cpus,
        compiler_runs: records.len(),
        failed_runs: records.iter().filter(|r| r.status.errors).count(),
        compiler_wall_ns,
        compiler_cpu_ns: records.iter().map(|r| r.time.user_ns + r.time.sys_ns).sum(),
        gc_ns: records.iter().map(|r| r.gc.wall_ns).sum(),
        compiler_busy_ns: sweep.busy_ns,
        average_parallelism: if sweep.busy_ns > 0 {
            compiler_wall_ns as f64 / sweep.busy_ns as f64
        } else {
            0.0
        },
        max_parallelism: sweep.max_parallelism,
        max_peak_rss_bytes: records
            .iter()
            .map(|r| r.memory.peak_rss_bytes)
            .max()
            .unwrap_or(0),
        max_concurrent_rss_bytes: sweep.max_concurrent_rss,
    };

    Summary {
        schema: SUMMARY_SCHEMA,
        command: session.command.clone(),
        project_root: root.clone(),
        exit: session.exit.clone(),
        build,
        units,
        phases,
        passes,
        timevars,
        timevar_units,
        functions,
        causes,
        unmeasured_compilers: session.unmeasured_compilers.clone(),
        ccache: session.ccache,
        unreadable_records: unreadable,
    }
}

/// For sources compiled more than once, a label for each compile that tells
/// it apart from the others: the options not shared by all of them, or, when
/// some share the same options (one source in several targets), the parts of
/// their dump directory (where the build puts the object) not shared by all.
fn variant_labels(sources: &[String], records: &[Invocation], root: &Path) -> Vec<Option<String>> {
    let mut out = vec![None; sources.len()];
    let mut by_source: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, s) in sources.iter().enumerate() {
        by_source.entry(s).or_default().push(i);
    }
    for indices in by_source.values().filter(|v| v.len() > 1) {
        let options: Vec<Vec<String>> = indices
            .iter()
            .map(|&i| compile_options(&records[i], root))
            .collect();
        let mut labels = not_shared(&options, " ");
        if !all_distinct(&labels) {
            let dirs: Vec<Vec<String>> = indices.iter().map(|&i| dump_dir(&records[i])).collect();
            labels = not_shared(&dirs, "/");
        }
        if !all_distinct(&labels) {
            for (k, label) in labels.iter_mut().enumerate() {
                let n = format!("#{}", k + 1);
                *label = if label.is_empty() {
                    n
                } else {
                    format!("{label} {n}")
                };
            }
        }
        for (k, &i) in indices.iter().enumerate() {
            if !labels[k].is_empty() {
                out[i] = Some(std::mem::take(&mut labels[k]));
            }
        }
    }
    out
}

/// For each list, its items that are not in every list, joined.
fn not_shared(lists: &[Vec<String>], sep: &str) -> Vec<String> {
    lists
        .iter()
        .map(|list| {
            list.iter()
                .filter(|item| !lists.iter().all(|other| other.contains(item)))
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(sep)
        })
        .collect()
}

fn all_distinct(labels: &[String]) -> bool {
    let set: std::collections::HashSet<&String> = labels.iter().collect();
    set.len() == labels.len()
}

/// The components of the compile's dump directory (`-dumpdir`), which the
/// GCC driver derives from the output file.
fn dump_dir(r: &Invocation) -> Vec<String> {
    let argv = &r.process.argv;
    argv.iter()
        .position(|a| a == "-dumpdir")
        .and_then(|i| argv.get(i + 1))
        .map(|d| {
            d.split('/')
                .filter(|c| !c.is_empty() && *c != ".")
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The options of a compiler command that describe the compile, without
/// per-file paths (outputs, dump and dependency files, plugins). Options
/// whose value is a separate argument are joined with it, and paths are
/// shown relative to the project root.
pub fn compile_options(r: &Invocation, root: &Path) -> Vec<String> {
    const SKIP_WITH_VALUE: &[&str] = &[
        "-o",
        "-MD",
        "-MMD",
        "-MF",
        "-MT",
        "-MQ",
        "-dumpdir",
        "-dumpbase",
        "-dumpbase-ext",
        "-auxbase",
        "-auxbase-strip",
    ];
    const WITH_VALUE: &[&str] = &["-D", "-U", "-x", "-imultiarch", "-imultilib", "--param"];
    const WITH_PATH: &[&str] = &[
        "-isystem",
        "-iquote",
        "-idirafter",
        "-include",
        "-imacros",
        "-iprefix",
        "-iwithprefix",
        "-iwithprefixbefore",
        "-isysroot",
    ];
    let path = |p: &str| crate::causes::display_path(&r.process.cwd, p, root);
    let mut out = Vec::new();
    let mut args = r.process.argv.iter().skip(1);
    while let Some(a) = args.next() {
        let a = a.as_str();
        if SKIP_WITH_VALUE.contains(&a) {
            args.next();
        } else if a == "-I" {
            if let Some(v) = args.next() {
                out.push(format!("-I{}", path(v)));
            }
        } else if WITH_VALUE.contains(&a) {
            if let Some(v) = args.next() {
                out.push(format!("{a}{v}"));
            }
        } else if WITH_PATH.contains(&a) {
            if let Some(v) = args.next() {
                out.push(format!("{a} {}", path(v)));
            }
        } else if let Some(p) = a.strip_prefix("-I") {
            out.push(format!("-I{}", path(p)));
        } else if a.starts_with('-') && !a.starts_with("-fplugin") {
            out.push(a.to_owned());
        }
    }
    out
}

/// The deepest directory that contains every unit's main input, so that a
/// build directory outside the source tree (`../src/...`) still gives short
/// names. Falls back to the build's directory when the sources share no
/// meaningful prefix.
fn project_root(records: &[Invocation], build_cwd: &Path) -> PathBuf {
    let mut root: Option<PathBuf> = None;
    for r in records {
        let Some(input) = r.unit.main_input.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        let path = normalize(&Path::new(&r.process.cwd).join(input));
        let Some(dir) = path.parent() else { continue };
        root = Some(match root {
            None => dir.to_path_buf(),
            Some(current) => current
                .components()
                .zip(dir.components())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect(),
        });
    }
    match root {
        Some(root) if root.components().count() > 2 => root,
        _ => normalize(build_cwd),
    }
}

/// The main input as given to the compiler, made relative to the project root
/// when it lies below it.
fn source_name(r: &Invocation, build_cwd: &Path) -> String {
    let Some(input) = r.unit.main_input.as_deref().filter(|s| !s.is_empty()) else {
        return format!(
            "<{} pid {}>",
            r.gcc.frontend.as_deref().unwrap_or("?"),
            r.process.pid
        );
    };
    let path = Path::new(&r.process.cwd).join(input);
    let normalized = normalize(&path);
    normalized
        .strip_prefix(normalize(build_cwd))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| normalized.display().to_string())
}

/// Lexically resolve "." and ".." (the files may no longer exist).
pub(crate) fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

struct Sweep {
    attributed: Vec<u64>,
    busy_ns: u64,
    max_parallelism: usize,
    max_concurrent_rss: u64,
}

/// Walk the compiler processes' start and end times in order. Each instant is
/// shared equally among the processes running at that instant.
fn sweep(records: &[Invocation]) -> Sweep {
    let mut events: Vec<(u64, bool, usize)> = Vec::with_capacity(records.len() * 2);
    for (i, r) in records.iter().enumerate() {
        // Ends sort before starts at the same instant.
        events.push((r.time.start_ns, true, i));
        events.push((r.time.end_ns.max(r.time.start_ns), false, i));
    }
    events.sort_by_key(|&(t, is_start, i)| (t, is_start, i));

    let mut attributed = vec![0f64; records.len()];
    let mut active: Vec<usize> = Vec::new();
    let mut busy_ns = 0;
    let mut max_parallelism = 0;
    let mut max_concurrent_rss = 0;
    let mut last_t = events.first().map_or(0, |e| e.0);
    for (t, is_start, i) in events {
        if !active.is_empty() && t > last_t {
            let dt = (t - last_t) as f64;
            let share = dt / active.len() as f64;
            for &a in &active {
                attributed[a] += share;
            }
            busy_ns += t - last_t;
        }
        last_t = t;
        if is_start {
            active.push(i);
            max_parallelism = max_parallelism.max(active.len());
            let rss: u64 = active
                .iter()
                .map(|&a| records[a].memory.peak_rss_bytes)
                .sum();
            max_concurrent_rss = max_concurrent_rss.max(rss);
        } else if let Some(pos) = active.iter().position(|&a| a == i) {
            active.swap_remove(pos);
        }
    }
    Sweep {
        attributed: attributed.into_iter().map(|a| a.round() as u64).collect(),
        busy_ns,
        max_parallelism,
        max_concurrent_rss,
    }
}

fn is_record(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.ends_with(".json") || name.ends_with(".json.gz")
}

/// The most recent session in `<dir>/.gnumonic`.
pub fn latest_session(dir: &Path) -> Result<PathBuf> {
    let root = dir.join(crate::dirs::ROOT);
    let mut sessions: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(&root)
        .with_context(|| format!("no sessions in {}", root.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.join("session.json").is_file())
        .filter_map(|p| {
            Some((
                fs::metadata(p.join("session.json")).ok()?.modified().ok()?,
                p,
            ))
        })
        .collect();
    sessions.sort();
    sessions
        .pop()
        .map(|(_, p)| p)
        .with_context(|| format!("no sessions in {}", root.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(start: u64, end: u64, rss: u64) -> Invocation {
        let value = serde_json::json!({
            "schema": crate::invocation::SCHEMA,
            "gcc": {"version": "16.2.0", "frontend": "cc1plus"},
            "process": {"pid": 1, "ppid": 0, "cwd": "/src/build", "argv": []},
            "unit": {"main_input": "../a.cc"},
            "time": {"start_ns": start, "end_ns": end, "user_ns": 0, "sys_ns": 0},
            "memory": {"peak_rss_bytes": rss},
            "timevars": null,
            "passes": [],
            "functions": {"list": [], "files": []},
            "status": {"errors": false},
            "diagnostics": {"markers_without_pass": 0, "stale_pass_frames": 0, "timer_owned": false, "finish_ns": 0}
        });
        Invocation::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap()
    }

    #[test]
    fn sweep_shares_overlapping_time() {
        // a: [0, 100), b: [50, 150), c: [200, 300)
        let records = [record(0, 100, 10), record(50, 150, 20), record(200, 300, 5)];
        let s = sweep(&records);
        assert_eq!(s.attributed, [75, 75, 100]);
        assert_eq!(s.busy_ns, 250);
        assert_eq!(s.max_parallelism, 2);
        assert_eq!(s.max_concurrent_rss, 30);
        assert_eq!(s.attributed.iter().sum::<u64>(), s.busy_ns);
    }

    #[test]
    fn back_to_back_runs_do_not_overlap() {
        let records = [record(0, 100, 10), record(100, 200, 20)];
        let s = sweep(&records);
        assert_eq!(s.max_parallelism, 1);
        assert_eq!(s.max_concurrent_rss, 20);
    }

    #[test]
    fn project_root_is_the_common_source_directory() {
        let mut a = record(0, 1, 0);
        a.unit.main_input = Some("/work/proj/src/a.cc".into());
        let mut b = record(0, 1, 0);
        b.unit.main_input = Some("/work/proj/test/b.cc".into());
        assert_eq!(
            project_root(&[a.clone(), b], Path::new("/work/build")),
            PathBuf::from("/work/proj")
        );
        let mut c = record(0, 1, 0);
        c.unit.main_input = Some("/other/c.cc".into());
        assert_eq!(
            project_root(&[a, c], Path::new("/work/build")),
            PathBuf::from("/work/build")
        );
    }

    #[test]
    fn source_names_are_relative_to_the_build() {
        let r = record(0, 1, 0);
        assert_eq!(source_name(&r, Path::new("/src")), "a.cc");
        assert_eq!(source_name(&r, Path::new("/other")), "/src/a.cc");
    }

    fn compile(argv: &[&str]) -> Invocation {
        let mut r = record(0, 1, 0);
        r.process.argv = argv.iter().map(|a| a.to_string()).collect();
        r
    }

    #[test]
    fn variants_are_told_apart_by_options_with_their_values() {
        let records = [
            compile(&["cc1plus", "-D", "A=1", "-std=c++17", "-o", "x.s"]),
            compile(&["cc1plus", "-D", "A=2", "-std=c++17", "-o", "y.s"]),
            compile(&["cc1plus", "-isystem", "/src/third/inc", "-std=c++20"]),
        ];
        let sources = vec!["a.cc".to_string(); 3];
        assert_eq!(
            variant_labels(&sources, &records, Path::new("/src")),
            [
                Some("-DA=1 -std=c++17".into()),
                Some("-DA=2 -std=c++17".into()),
                Some("-isystem third/inc -std=c++20".into()),
            ]
        );
    }

    #[test]
    fn variants_with_the_same_options_are_told_apart_by_dump_directory() {
        let records = [
            compile(&["cc1plus", "-O2", "-dumpdir", "CMakeFiles/lib.dir/src/"]),
            compile(&["cc1plus", "-O2", "-dumpdir", "test/CMakeFiles/t1.dir/"]),
            compile(&["cc1plus", "-O2", "-dumpdir", "test/CMakeFiles/t2.dir/"]),
            compile(&["cc1plus", "-O3"]),
        ];
        let sources = vec!["a.cc".to_string(); 3];
        assert_eq!(
            variant_labels(&sources, &records[..3], Path::new("/src")),
            [
                Some("lib.dir/src".into()),
                Some("test/t1.dir".into()),
                Some("test/t2.dir".into()),
            ]
        );
        // Neither tells them apart: numbered.
        let same = [records[3].clone(), records[3].clone()];
        assert_eq!(
            variant_labels(&sources[..2], &same, Path::new("/src")),
            [Some("#1".into()), Some("#2".into())]
        );
        // Compiled once: no label.
        assert_eq!(
            variant_labels(&sources[..1], &records[..1], Path::new("/src")),
            [None]
        );
    }
}
