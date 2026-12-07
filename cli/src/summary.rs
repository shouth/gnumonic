// SPDX-License-Identifier: Apache-2.0
//
// Aggregation of a session: the build as a whole, translation units ranked by
// cost, and where compile time goes across the build.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::checks;
use crate::copies::Copies;
use crate::invocation::Invocation;
use crate::paths::{Project, source_path};
use crate::pch::{self, Pch};
use crate::records::{self, Head};
use crate::scope::Scope;

/// A session's records as far as a report needs them.
#[derive(Debug)]
pub struct Session {
    pub info: SessionInfo,
    pub scope: Scope,
    /// Of the compiler runs the report is of: those in the scope, and those
    /// that make the precompiled headers they name.
    pub records: Vec<Invocation>,
    /// The other runs, whose sources are not in the scope.
    pub others: Vec<Head>,
    /// Configure checks, which are not in a report unless asked for.
    pub checks: Vec<Head>,
    /// Records that could not be read (e.g. truncated by a crash).
    pub unreadable: Vec<PathBuf>,
    /// The files of the project as the compilers read them.
    pub copies: Copies,
}

/// What the CLI records about the build itself (session.json).
#[derive(Debug, Clone, Deserialize)]
pub struct SessionInfo {
    pub schema: String,
    pub command: Vec<String>,
    pub cwd: String,
    pub start_ns: u64,
    pub end_ns: Option<u64>,
    /// Seconds since the Unix epoch.
    pub started_at: u64,
    pub exit: Option<SessionExit>,
    pub timevars: String,
    pub unmeasured_compilers: Vec<UnmeasuredCompiler>,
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

/// What is read of a session.
pub fn load(dir: &Path, scope: Scope, configure_checks: bool) -> Result<Session> {
    let is_check = |head: &Head| !configure_checks && checks::is_check(&head.cwd);
    let info = load_info(dir)?;
    let records = records::read(dir, |heads| {
        let in_scope = |head: &Head| scope.has_source(head.source.as_deref());
        let mut wanted: Vec<bool> = heads
            .iter()
            .map(|head| !is_check(head) && in_scope(head))
            .collect();
        let runs: Vec<&Pch> = heads.iter().map(|head| &head.pch).collect();
        pch::add_used(&runs, &mut wanted);
        wanted
    })?;
    let (checks, others) = records.heads.into_iter().partition(is_check);
    Ok(Session {
        info,
        scope,
        records: records.read,
        others,
        checks,
        unreadable: records.unreadable,
        copies: Copies::load(dir)?,
    })
}

/// No records, and all runs but configure checks as the others.
pub fn load_heads(dir: &Path) -> Result<Session> {
    let info = load_info(dir)?;
    let records = records::read(dir, |heads| vec![false; heads.len()])?;
    let is_check = |head: &Head| checks::is_check(&head.cwd);
    let (checks, others) = records.heads.into_iter().partition(is_check);
    Ok(Session {
        info,
        scope: Scope::default(),
        records: Vec::new(),
        others,
        checks,
        unreadable: records.unreadable,
        copies: Copies::load(dir)?,
    })
}

pub fn load_info(dir: &Path) -> Result<SessionInfo> {
    let path = dir.join("session.json");
    let session: SessionInfo = serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("invalid {}", path.display()))?;
    if session.schema != crate::run::SESSION_SCHEMA {
        bail!(
            "{} is from another version of gnumonic (schema {:?}, expected {:?})",
            dir.display(),
            session.schema,
            crate::run::SESSION_SCHEMA
        );
    }
    Ok(session)
}

impl Session {
    /// The sources of the runs the report is of.
    pub fn sources(&self) -> Vec<PathBuf> {
        self.records.iter().filter_map(source).collect()
    }

    /// Fails when there are runs, but none in the scope. Returns the paths of
    /// the scope that have no part in it.
    pub fn check_scope(&self) -> Result<Vec<PathBuf>> {
        let none = self.records.is_empty() && !self.others.is_empty();
        if let Some(scope) = self.scope.named().filter(|_| none) {
            bail!("no compiled source is in {scope} (gnumonic sources tells where they are)");
        }
        let others = self.others.iter().filter_map(|h| h.source.clone());
        let sources: Vec<PathBuf> = self.sources().into_iter().chain(others).collect();
        Ok(self.scope.without(&sources).map(Path::to_owned).collect())
    }

    /// The time of each record's run in the build (see `Sweep`).
    pub fn sweep(&self) -> Sweep {
        let record = |r: &Invocation| (r.time.start_ns, r.time.end_ns, r.memory.peak_rss_bytes);
        let head = |h: &Head| (h.time.start_ns, h.time.end_ns, h.peak_rss_bytes);
        let heads = self.others.iter().chain(&self.checks);
        let runs: Vec<_> = self
            .records
            .iter()
            .map(record)
            .chain(heads.map(head))
            .collect();
        sweep(&runs)
    }

    /// Of the build command.
    pub fn wall_ns(&self) -> u64 {
        let ends = self.records.iter().map(|r| r.time.end_ns);
        let end_ns = self
            .info
            .end_ns
            .or_else(|| ends.chain(self.others.iter().map(|h| h.time.end_ns)).max());
        end_ns.map_or(0, |end| end.saturating_sub(self.info.start_ns))
    }
}

fn source(r: &Invocation) -> Option<PathBuf> {
    source_path(&r.process.cwd, r.unit.main_input.as_deref())
}

/// For sources compiled more than once, a label for each compile that tells
/// it apart from the others: the options not shared by all of them, or, when
/// some share the same options (one source in several targets), the parts of
/// their dump directory (where the build puts the object) not shared by all.
/// Of runs given by their directory and arguments.
pub fn variants(
    sources: &[String],
    runs: &[(&str, &[String])],
    project: &Project,
) -> Vec<Option<String>> {
    let mut out = vec![None; sources.len()];
    let mut by_source: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, s) in sources.iter().enumerate() {
        by_source.entry(s).or_default().push(i);
    }
    for indices in by_source.values().filter(|v| v.len() > 1) {
        let options: Vec<Vec<String>> = indices
            .iter()
            .map(|&i| options_of(runs[i].0, runs[i].1, project))
            .collect();
        let mut labels = not_shared(&options, " ");
        if !all_distinct(&labels) {
            let dirs: Vec<Vec<String>> = indices.iter().map(|&i| dump_dir(runs[i].1)).collect();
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

/// The directory where the build puts a compile's output: its dump directory
/// (`-dumpdir`), which the GCC driver derives from the output file, absolute
/// and without a trailing slash. None when the compiler was not given one
/// (before GCC 11).
pub fn output_dir(cwd: &str, argv: &[String]) -> Option<String> {
    let dir = argv
        .iter()
        .position(|a| a == "-dumpdir")
        .and_then(|i| argv.get(i + 1))?;
    let dir = crate::paths::normalize(&Path::new(cwd).join(dir));
    Some(dir.to_string_lossy().trim_end_matches('/').to_owned())
}

/// The components of the compile's dump directory (`-dumpdir`), which the
/// GCC driver derives from the output file.
fn dump_dir(argv: &[String]) -> Vec<String> {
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
/// shown relative to the project root. Of a run given by its directory and
/// arguments.
pub fn options_of(cwd: &str, argv: &[String], project: &Project) -> Vec<String> {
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
    let path = |p: &str| project.display(cwd, p);
    let mut out = Vec::new();
    let mut args = argv.iter().skip(1);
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

/// The build's compiler runs over time.
pub struct Sweep {
    /// Of each run: its time with each instant shared equally among the runs
    /// at that instant.
    pub attributed: Vec<u64>,
    pub busy_ns: u64,
    pub max_parallelism: usize,
    pub max_concurrent_rss: u64,
    /// The runs' times, summed.
    pub total_ns: u64,
}

/// Walk the starts and ends of compiler runs (start, end, peak RSS) in order.
pub fn sweep(runs: &[(u64, u64, u64)]) -> Sweep {
    let mut events: Vec<(u64, bool, usize)> = Vec::with_capacity(runs.len() * 2);
    let mut total_ns = 0;
    for (i, &(start, end, _)) in runs.iter().enumerate() {
        // Ends sort before starts at the same instant.
        events.push((start, true, i));
        events.push((end.max(start), false, i));
        total_ns += end.saturating_sub(start);
    }
    events.sort_by_key(|&(t, is_start, i)| (t, is_start, i));

    let mut attributed = vec![0f64; runs.len()];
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
            let rss: u64 = active.iter().map(|&a| runs[a].2).sum();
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
        total_ns,
    }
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
pub(crate) mod tests {
    use super::*;
    use crate::invocation::test_record;

    fn record(start: u64, end: u64, rss: u64) -> Invocation {
        test_record(serde_json::json!({
            "process": {"pid": 1, "ppid": 0, "cwd": "/src/build", "argv": []},
            "unit": {"main_input": "../a.cc"},
            "time": {"start_ns": start, "end_ns": end, "user_ns": 0, "sys_ns": 0},
            "memory": {"peak_rss_bytes": rss},
        }))
    }

    #[test]
    fn sweep_shares_overlapping_time() {
        // a: [0, 100), b: [50, 150), c: [200, 300)
        let s = sweep(&[(0, 100, 10), (50, 150, 20), (200, 300, 5)]);
        assert_eq!(s.attributed, [75, 75, 100]);
        assert_eq!(s.busy_ns, 250);
        assert_eq!(s.max_parallelism, 2);
        assert_eq!(s.max_concurrent_rss, 30);
        assert_eq!(s.attributed.iter().sum::<u64>(), s.busy_ns);
    }

    #[test]
    fn back_to_back_runs_do_not_overlap() {
        let s = sweep(&[(0, 100, 10), (100, 200, 20)]);
        assert_eq!(s.max_parallelism, 1);
        assert_eq!(s.max_concurrent_rss, 20);
    }

    pub(crate) fn head(source: &str, start_ns: u64, end_ns: u64) -> Head {
        Head {
            cwd: "/src/build".into(),
            source: Some(source.into()),
            time: record(start_ns, end_ns, 0).time,
            peak_rss_bytes: 7,
            pch: Pch::default(),
        }
    }

    pub(crate) fn session(paths: &[&str], records: Vec<Invocation>, others: Vec<Head>) -> Session {
        let info = serde_json::json!({
            "schema": crate::run::SESSION_SCHEMA, "command": ["make"], "cwd": "/src/build",
            "start_ns": 0, "end_ns": 1000, "started_at": 0, "exit": {"code": 0}, "timevars": "auto",
            "unmeasured_compilers": [], "ccache": false, "host": {"cpus": 4},
        });
        let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        Session {
            info: serde_json::from_value(info).unwrap(),
            scope: Scope::new(Path::new("/src"), &paths, &[]).unwrap(),
            records,
            others,
            checks: Vec::new(),
            unreadable: Vec::new(),
            copies: Copies::default(),
        }
    }

    #[test]
    fn a_scope_without_units() {
        let others = || vec![head("/src/b.cc", 0, 1)];
        let err = session(&["x"], Vec::new(), others())
            .check_scope()
            .unwrap_err();
        assert!(
            err.to_string().contains("no compiled source is in x"),
            "{err}"
        );
        // Nothing was compiled at all.
        assert!(
            session(&["x"], Vec::new(), Vec::new())
                .check_scope()
                .is_ok()
        );
        let some = session(&["a.cc", "x"], vec![record(0, 1, 0)], others());
        assert_eq!(some.check_scope().unwrap(), [PathBuf::from("x")]);
    }

    fn project(root: &str) -> Project {
        Project::new(Path::new(root), Scope::default())
    }

    /// As the database has them: of each run, its directory and arguments.
    fn labels(
        sources: &[String],
        records: &[Invocation],
        project: &Project,
    ) -> Vec<Option<String>> {
        let runs: Vec<(&str, &[String])> = records
            .iter()
            .map(|r| (r.process.cwd.as_str(), r.process.argv.as_slice()))
            .collect();
        variants(sources, &runs, project)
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
            labels(&sources, &records, &project("/src")),
            [
                Some("-DA=1 -std=c++17".into()),
                Some("-DA=2 -std=c++17".into()),
                Some("-isystem third/inc -std=c++20".into()),
            ]
        );
    }

    #[test]
    fn the_output_directory_is_the_dump_directory_from_the_compilers_directory() {
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            output_dir(
                "/b/build",
                &argv(&["cc1plus", "-dumpdir", "Source/CMakeFiles/Lib.dir/", "x.cxx"])
            ),
            Some("/b/build/Source/CMakeFiles/Lib.dir".to_owned())
        );
        assert_eq!(
            output_dir("/b", &argv(&["cc1plus", "-dumpdir", "../o/"])),
            Some("/o".to_owned())
        );
        assert_eq!(output_dir("/b", &argv(&["cc1plus", "x.cxx"])), None);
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
            labels(&sources, &records[..3], &project("/src")),
            [
                Some("lib.dir/src".into()),
                Some("test/t1.dir".into()),
                Some("test/t2.dir".into()),
            ]
        );
        // Neither tells them apart: numbered.
        let same = [records[3].clone(), records[3].clone()];
        assert_eq!(
            labels(&sources[..2], &same, &project("/src")),
            [Some("#1".into()), Some("#2".into())]
        );
        // Compiled once: no label.
        assert_eq!(
            labels(&sources[..1], &records[..1], &project("/src")),
            [None]
        );
    }
}
