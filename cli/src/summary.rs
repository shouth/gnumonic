// SPDX-License-Identifier: Apache-2.0
//
// Aggregation of a session: the build as a whole, translation units ranked by
// cost, and where compile time goes across the build.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::checks;
use crate::copies::{Copies, State};
use crate::functions::{self, Functions};
use crate::headers::{self, HeaderTotal};
use crate::invocation::{Invocation, Phase, Timevar};
use crate::paths::{Project, source_path};
use crate::pch::{self, Pch};
use crate::records::{self, Head};
use crate::scope::{self, Scope};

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

/// Compiler runs that are not in a report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LeftOut {
    pub runs: usize,
    /// Their wall times, summed.
    pub wall_ns: u64,
}

impl LeftOut {
    fn of(heads: &[Head]) -> Self {
        LeftOut {
            runs: heads.len(),
            wall_ns: heads.iter().map(|h| h.time.wall_ns()).sum(),
        }
    }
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

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub command: Vec<String>,
    /// What the report is of, when not of the whole build.
    pub scope: Option<scope::Named>,
    #[serde(skip)]
    pub project: Project,
    pub exit: Option<SessionExit>,
    pub build: BuildStats,
    pub units: Vec<UnitStats>,
    pub phases: Vec<(Phase, u64)>,
    pub passes: Vec<PassTotal>,
    /// The versions of GCC that made the runs, the most runs first.
    pub compilers: Vec<Compiler>,
    /// GCC timevars summed over the units that reported them. Categories
    /// overlap (e.g. name lookup happens during template instantiation).
    pub timevars: Vec<TimevarTotal>,
    pub timevar_units: usize,
    /// Units with timevars that gnumonic does not understand.
    pub unread_timevars: usize,
    pub functions: Functions,
    pub headers: Vec<HeaderTotal>,
    pub unmeasured_compilers: Vec<UnmeasuredCompiler>,
    /// ccache appears to be in use: units served from its cache were not
    /// compiled and are missing.
    pub ccache: bool,
    /// Runs in the report that make precompiled headers for those in its scope.
    pub precompiled: usize,
    /// Runs whose sources are not in the report's scope.
    pub others: LeftOut,
    /// Configure checks that are not in the report.
    pub checks: LeftOut,
    /// Records that could not be read (e.g. truncated by a crash).
    pub unreadable_records: Vec<PathBuf>,
    /// What makes the measurements less than whole.
    pub health: Health,
}

/// What makes a session's measurements less than whole, besides what is left
/// out of the report on purpose.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Health {
    /// Function bodies whose time could not be told (their start or end was
    /// not seen, or an enclosing one ended first), and the time of those
    /// given up, which no other body has.
    pub untimed_bodies: u64,
    pub untimed_ns: u64,
    /// Units where a pass was left open: gnumonic's marks of passes did not
    /// match GCC's.
    pub pass_mismatch_units: usize,
    /// gnumonic's own time in its callbacks in the compiler runs: measuring
    /// slows GCC down more than that (GCC's timers, sampling, being called
    /// after every pass), which is in the times told.
    pub own_ns: u64,
    /// Files of the project that changed while the build read them: they are
    /// not kept, and what is written on their lines is not shown.
    pub changed_files: Vec<String>,
}

/// What makes the records' measurements less than whole.
fn health(session: &Session, project: &Project) -> Health {
    let mut h = Health::default();
    let mut files: HashSet<String> = HashSet::new();
    for r in &session.records {
        let d = &r.diagnostics;
        h.untimed_bodies += d.bodies_dropped + d.bodies_unmatched + d.bodies_open;
        h.untimed_ns += d.bodies_dropped_ns;
        // A marker after a pass that did not run (its gate was false) is as
        // it should be; a pass left open is not.
        if d.stale_pass_frames > 0 {
            h.pass_mismatch_units += 1;
        }
        h.own_ns += r.own_by_phase().iter().map(|&(_, ns)| ns).sum::<u64>();
        let read = r
            .includes
            .iter()
            .flat_map(|inc| inc.files.iter().map(|f| f.path.as_str()));
        for path in read.chain(r.unit.main_input.as_deref()) {
            files.insert(project.display(&r.process.cwd, path));
        }
    }
    let changed = |f: &String| session.copies.of(&project.root().join(f)) == Some(&State::Changed);
    let mut changed: Vec<String> = files
        .into_iter()
        .filter(|f| project.contains(f))
        .filter(changed)
        .collect();
    changed.sort();
    h.changed_files = changed;
    h
}

/// Runs and the sums of their times are those the report is of; what several
/// do at once is told of all runs of the build.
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
    pub wall_ns: u64,
    /// Estimated share of the build's wall time: the unit's running time with
    /// each instant divided among the compiler processes running then.
    pub attributed_ns: u64,
    pub peak_rss_bytes: u64,
    pub phases: [(Phase, u64); 8],
    pub errors: bool,
}

/// A pass, over the instances of its name.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PassTotal {
    pub name: String,
    pub self_ns: u64,
    pub units: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TimevarTotal {
    pub name: String,
    pub wall_ns: u64,
    /// What GCC allocated in its collected heap under it.
    pub ggc_bytes: u64,
}

/// A version of GCC, and how many runs of the report it made.
#[derive(Debug, Clone, Serialize)]
pub struct Compiler {
    pub version: String,
    pub runs: usize,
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

    fn project(&self) -> Project {
        let root = match self.scope.has_paths() {
            true => self.scope.dir(&self.sources()),
            false => sources_dir(self.records.iter().filter(|r| !self.is_added(r))),
        };
        // Paths that share no meaningful prefix: the build's directory.
        let root = root.unwrap_or_else(|| self.info.cwd.clone().into());
        // What precompiled headers are made of is the project's.
        let added = self.records.iter().filter(|r| self.is_added(r));
        let files = added.flat_map(|r| {
            let header = Pch::new(&r.process.cwd, &r.process.argv).header();
            source(r).into_iter().chain(header)
        });
        Project::new(&root, self.scope.clone()).with(files)
    }

    /// Whether a run is in the report for the precompiled header it makes only.
    fn is_added(&self, r: &Invocation) -> bool {
        !self.scope.has_source(source(r).as_deref())
    }
}

fn source(r: &Invocation) -> Option<PathBuf> {
    source_path(&r.process.cwd, r.unit.main_input.as_deref())
}

pub fn summarize(session: &Session) -> Summary {
    let project = session.project();
    let records = session.records.as_slice();
    let sweep = session.sweep();

    let mut units: Vec<UnitStats> = Vec::with_capacity(records.len());
    let mut phases = Phase::ALL.map(|p| (p, 0));
    let mut passes: HashMap<&str, PassTotal> = HashMap::new();
    let mut timevars: HashMap<String, TimevarTotal> = HashMap::new();
    let mut timevar_units = 0;
    let mut unread_timevars = 0;
    for (index, r) in records.iter().enumerate() {
        let of_unit = r.phases();
        for (total, (_, ns)) in phases.iter_mut().zip(of_unit) {
            total.1 += ns;
        }
        units.push(UnitStats {
            index,
            source: source_name(r, &project),
            variant: None,
            wall_ns: r.time.wall_ns(),
            attributed_ns: sweep.attributed[index],
            peak_rss_bytes: r.memory.peak_rss_bytes,
            phases: of_unit,
            errors: r.status.errors,
        });
        for (name, ns) in r.passes_by_name() {
            let total = passes.entry(name).or_default();
            total.self_ns += ns;
            total.units += 1;
        }
        let reported = r.timevars();
        unread_timevars += usize::from(reported.is_err());
        let reported = reported.unwrap_or_default();
        timevar_units += usize::from(!reported.is_empty());
        for t in Timevar::listed(reported) {
            let total = timevars.entry(t.name).or_default();
            total.wall_ns += t.wall_ns;
            total.ggc_bytes += t.ggc_bytes;
        }
    }
    let sources: Vec<String> = units.iter().map(|u| u.source.clone()).collect();
    for (u, v) in units
        .iter_mut()
        .zip(variant_labels(&sources, records, &project))
    {
        u.variant = v;
    }
    units.sort_by_key(|u| std::cmp::Reverse(u.wall_ns));

    let mut passes: Vec<PassTotal> = passes
        .into_iter()
        .map(|(name, total)| PassTotal {
            name: name.to_owned(),
            ..total
        })
        .collect();
    passes.sort_by(|a, b| b.self_ns.cmp(&a.self_ns).then(a.name.cmp(&b.name)));
    let mut timevars: Vec<TimevarTotal> = timevars
        .into_iter()
        .map(|(name, total)| TimevarTotal { name, ..total })
        .collect();
    timevars.sort_by(|a, b| b.wall_ns.cmp(&a.wall_ns).then(a.name.cmp(&b.name)));

    let compiler_wall_ns: u64 = records.iter().map(|r| r.time.wall_ns()).sum();
    let build = BuildStats {
        wall_ns: session.wall_ns(),
        cpus: session.info.host.cpus,
        compiler_runs: records.len(),
        failed_runs: records.iter().filter(|r| r.status.errors).count(),
        compiler_wall_ns,
        compiler_cpu_ns: records.iter().map(|r| r.time.user_ns + r.time.sys_ns).sum(),
        gc_ns: records.iter().map(|r| r.gc.wall_ns).sum(),
        compiler_busy_ns: sweep.busy_ns,
        average_parallelism: sweep.average_parallelism(),
        max_parallelism: sweep.max_parallelism,
        max_peak_rss_bytes: records
            .iter()
            .map(|r| r.memory.peak_rss_bytes)
            .max()
            .unwrap_or(0),
        max_concurrent_rss_bytes: sweep.max_concurrent_rss,
    };

    let health = health(session, &project);
    Summary {
        command: session.info.command.clone(),
        scope: session.scope.named(),
        exit: session.info.exit.clone(),
        build,
        units,
        phases: phases.to_vec(),
        passes,
        compilers: {
            let mut runs: HashMap<&str, usize> = HashMap::new();
            for r in records {
                *runs.entry(r.gcc.version.as_str()).or_default() += 1;
            }
            let mut list: Vec<Compiler> = runs
                .into_iter()
                .map(|(version, runs)| Compiler {
                    version: version.to_owned(),
                    runs,
                })
                .collect();
            list.sort_by(|a, b| b.runs.cmp(&a.runs).then(a.version.cmp(&b.version)));
            list
        },
        timevars,
        timevar_units,
        unread_timevars,
        functions: functions::analyze(records, &project),
        headers: headers::analyze(records, &project),
        project,
        unmeasured_compilers: session.info.unmeasured_compilers.clone(),
        ccache: session.info.ccache,
        precompiled: records.iter().filter(|r| session.is_added(r)).count(),
        others: LeftOut::of(&session.others),
        checks: LeftOut::of(&session.checks),
        unreadable_records: session.unreadable.clone(),
        health,
    }
}

/// For sources compiled more than once, a label for each compile that tells
/// it apart from the others: the options not shared by all of them, or, when
/// some share the same options (one source in several targets), the parts of
/// their dump directory (where the build puts the object) not shared by all.
fn variant_labels(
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

/// The same of runs given by their directory and arguments.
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
/// shown relative to the project root.
pub fn compile_options(r: &Invocation, project: &Project) -> Vec<String> {
    options_of(&r.process.cwd, &r.process.argv, project)
}

/// The same of a run given by its directory and arguments.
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

/// The deepest directory that contains every unit's source (but those of
/// configure checks, which can be the build system's), so that a build
/// directory outside the source tree (`../src/...`) still gives short names.
fn sources_dir<'a>(records: impl IntoIterator<Item = &'a Invocation>) -> Option<PathBuf> {
    let sources: Vec<PathBuf> = records
        .into_iter()
        .filter(|r| !checks::is_check(&r.process.cwd))
        .filter_map(source)
        .collect();
    crate::paths::sources_root(sources.iter().map(PathBuf::as_path))
}

/// The main input as given to the compiler, made relative to the project root
/// when it lies below it.
fn source_name(r: &Invocation, project: &Project) -> String {
    let Some(input) = r.unit.main_input.as_deref().filter(|s| !s.is_empty()) else {
        return format!(
            "<{} pid {}>",
            r.gcc.frontend.as_deref().unwrap_or("?"),
            r.process.pid
        );
    };
    project.display(&r.process.cwd, input)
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

impl Sweep {
    fn average_parallelism(&self) -> f64 {
        match self.busy_ns {
            0 => 0.0,
            busy => self.total_ns as f64 / busy as f64,
        }
    }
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
        assert_eq!(s.average_parallelism(), 300.0 / 250.0);
        assert_eq!(s.attributed.iter().sum::<u64>(), s.busy_ns);
    }

    #[test]
    fn back_to_back_runs_do_not_overlap() {
        let s = sweep(&[(0, 100, 10), (100, 200, 20)]);
        assert_eq!(s.max_parallelism, 1);
        assert_eq!(s.max_concurrent_rss, 20);
    }

    #[test]
    fn the_project_is_in_the_common_source_directory() {
        let mut a = record(0, 1, 0);
        a.unit.main_input = Some("/work/proj/src/a.cc".into());
        let mut b = record(0, 1, 0);
        b.unit.main_input = Some("/work/proj/test/b.cc".into());
        assert_eq!(sources_dir(&[a.clone(), b]), Some("/work/proj".into()));
        let mut c = record(0, 1, 0);
        c.unit.main_input = Some("/other/c.cc".into());
        assert_eq!(sources_dir(&[a, c]), None);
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
    fn what_runs_at_once_is_told_of_all_runs() {
        let records = vec![record(0, 100, 10)];
        let mut session = session(&["a.cc"], records, vec![head("/src/b.cc", 50, 100)]);
        session.checks = vec![head("/usr/c.cc", 100, 200)];
        let s = summarize(&session);
        assert_eq!((s.build.compiler_runs, s.build.compiler_wall_ns), (1, 100));
        // Half of the time that the other run was running.
        assert_eq!(s.units[0].attributed_ns, 75);
        assert_eq!(s.units[0].source, "a.cc");
        assert_eq!(s.build.max_parallelism, 2);
        assert_eq!(s.build.compiler_busy_ns, 200);
        assert_eq!(s.build.average_parallelism, 250.0 / 200.0);
        assert_eq!(s.build.max_concurrent_rss_bytes, 17);
        assert_eq!((s.others.runs, s.others.wall_ns), (1, 50));
        assert_eq!((s.checks.runs, s.checks.wall_ns), (1, 100));
        assert!(session.check_scope().unwrap().is_empty());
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

    #[test]
    fn configure_checks_do_not_tell_the_project_root() {
        let mut a = record(0, 1, 0);
        a.unit.main_input = Some("/work/proj/src/a.cc".into());
        let mut check = record(0, 1, 0);
        check.process.cwd = "/work/proj/b/CMakeFiles/CMakeTmp".into();
        check.unit.main_input = Some("/usr/share/cmake/Modules/CMakeCXXCompilerABI.cpp".into());
        assert_eq!(sources_dir(&[check, a]), Some("/work/proj/src".into()));
    }

    #[test]
    fn source_names_are_relative_to_the_build() {
        let r = record(0, 1, 0);
        assert_eq!(source_name(&r, &project("/src")), "a.cc");
        assert_eq!(source_name(&r, &project("/other")), "/src/a.cc");
    }

    fn project(root: &str) -> Project {
        Project::new(Path::new(root), Scope::default())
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
            variant_labels(&sources, &records, &project("/src")),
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
            variant_labels(&sources, &records[..3], &project("/src")),
            [
                Some("lib.dir/src".into()),
                Some("test/t1.dir".into()),
                Some("test/t2.dir".into()),
            ]
        );
        // Neither tells them apart: numbered.
        let same = [records[3].clone(), records[3].clone()];
        assert_eq!(
            variant_labels(&sources[..2], &same, &project("/src")),
            [Some("#1".into()), Some("#2".into())]
        );
        // Compiled once: no label.
        assert_eq!(
            variant_labels(&sources[..1], &records[..1], &project("/src")),
            [None]
        );
    }
}
