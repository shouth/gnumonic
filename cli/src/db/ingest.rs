// SPDX-License-Identifier: Apache-2.0
//
// From a session's records to its database: the records are read a few at a
// time, in parallel, and each becomes its rows of the fact tables, written as
// they come; what is the same over the build (files, functions, templates,
// passes, instances) is gathered as it comes and written at the end, the first
// seen of each kept. No more than a few records are held at once.
//
// What is done here is only what needs GCC's knowledge or a record as a
// whole: ids, paths, estimates from samples, trees as tables. All that sums,
// ranks or picks is done by queries.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use datafusion::arrow::array::RecordBatch;
use datafusion::parquet::arrow::ArrowWriter;
use datafusion::parquet::basic::{Compression, ZstdLevel};
use datafusion::parquet::file::properties::WriterProperties;

use super::key::Key;
use super::tables::*;
use super::tree::Walk;
use crate::copies::{Copies, State};
use crate::functions::{group_key, identity, strip_clone_suffix};
use crate::invocation::{BodyKind, Invocation, Phase, RequestKind, Timevar};
use crate::paths::{is_pseudo_file, normalize, source_path, sources_root};
use crate::pch::{self, Pch};
use crate::records::{self, Head, in_parallel};
use crate::summary::SessionInfo;

/// Records read at once, per thread.
const PER_THREAD: usize = 2;

pub struct Ingested {
    pub runs: usize,
    pub unreadable: usize,
}

/// Writes the database of the session at `session` into `out`, a new directory.
pub fn ingest(session: &Path, info: &SessionInfo, out: &Path) -> Result<Ingested> {
    fs::create_dir_all(out).with_context(|| format!("cannot create {}", out.display()))?;
    let mut writer = Writer::new(out);

    // The runs, numbered by when they started.
    let files = records::list(session)?;
    let heads = in_parallel(&files, |path| records::read_head(path));
    let mut runs: Vec<(PathBuf, Head)> = Vec::new();
    let mut unreadable = UnreadableRecords::default();
    for (path, head) in files.into_iter().zip(heads) {
        match head {
            Ok(head) => runs.push((path, head)),
            Err(_) => unreadable.path.push(path.display().to_string()),
        }
    }
    runs.sort_by(|a, b| (a.1.time.start_ns, &a.0).cmp(&(b.1.time.start_ns, &b.0)));

    let mut dims = Dims::default();
    let mut pch_uses = PchUses::default();
    let pchs: Vec<&Pch> = runs.iter().map(|(_, h)| &h.pch).collect();
    for (run, used) in pch::uses(&pchs).into_iter().enumerate() {
        for pch_run in used.into_iter().filter(|&u| u != run) {
            pch_uses.run.push(run as i32);
            pch_uses.pch_run.push(pch_run as i32);
        }
    }
    writer.write(PchUses::NAME, pch_uses.batch())?;

    // What several runs do at once, of all of them.
    let times: Vec<(u64, u64, u64)> = runs
        .iter()
        .map(|(_, h)| (h.time.start_ns, h.time.end_ns, h.peak_rss_bytes))
        .collect();
    let sweep = crate::summary::sweep(&times);
    let end_ns = info.end_ns.or_else(|| times.iter().map(|t| t.1).max());

    let build_start = info.start_ns;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let numbered: Vec<(usize, &Path)> = runs.iter().map(|(p, _)| p.as_path()).enumerate().collect();
    let mut sources = Vec::new();
    for chunk in numbered.chunks(threads * PER_THREAD) {
        let done = in_parallel(chunk, |&(run, path)| -> Result<Rows> {
            let record = records::read_file(path)?;
            Ok(rows(
                run as i32,
                &record,
                build_start,
                ns(sweep.attributed[run]),
            ))
        });
        for (result, &(_, path)) in done.into_iter().zip(chunk) {
            match result {
                Ok(rows) => {
                    if let Some(source) = rows.source.clone().filter(|_| !rows.check) {
                        sources.push(PathBuf::from(source));
                    }
                    rows.write(&mut writer, &mut dims)?;
                }
                Err(_) => unreadable.path.push(path.display().to_string()),
            }
        }
        for _ in chunk {
            crate::progress::tick();
        }
    }

    // What is the same over the build.
    let copies = Copies::load(session)?;
    let mut files = Files::default();
    let mut lines = SourceLines::default();
    let mut paths: Vec<(&i64, &(String, Option<i64>))> = dims.files.iter().collect();
    paths.sort_by(|a, b| a.1.0.cmp(&b.1.0));
    for (&id, (path, bytes)) in paths {
        let state = copies.of(Path::new(path));
        files.file.push(id);
        files.path.push(path.clone());
        files.bytes.push(*bytes);
        let most = dims.found.get(&id).and_then(|counts| {
            counts
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(f, _)| f)
        });
        files.found_in.push(match most {
            Some(Found::Dir(d) | Found::System(d)) => Some(d.clone()),
            _ => None,
        });
        files
            .found_system
            .push(matches!(most, Some(Found::System(_))));
        files.kept.push(state.map(|s| {
            match s {
                State::Copy(_) => "kept",
                State::Changed => "changed",
                State::Unreadable => "unreadable",
            }
            .to_owned()
        }));
        if let Some(text) = copies.text(Path::new(path)) {
            for (i, line) in text.lines().enumerate() {
                lines.file.push(id);
                lines.line.push(i as i32 + 1);
                lines.text.push(line.to_owned());
            }
        }
    }
    writer.write(Files::NAME, files.batch())?;
    writer.write(SourceLines::NAME, lines.batch())?;
    writer.write(Functions::NAME, dims.functions.batch())?;
    writer.write(Templates::NAME, dims.templates.batch())?;
    writer.write(Instances::NAME, dims.instances.batch())?;
    let (pass_nodes, pass_closure) = dims.passes.tables();
    writer.write(PassNodes::NAME, pass_nodes.batch())?;
    writer.write(PassClosure::NAME, pass_closure.batch())?;
    writer.write(Compilers::NAME, dims.compilers.batch())?;

    // Options, and what tells compiles of the same source apart.
    let root = sources_root(sources.iter().map(PathBuf::as_path));
    let project = crate::paths::Project::new(
        root.as_deref().unwrap_or(Path::new(&info.cwd)),
        Default::default(),
    );
    let r = &mut dims.runs;
    let units: Vec<usize> = (0..r.run.len()).filter(|&i| r.kind[i] == "unit").collect();
    // Runs without a source are each one of their own.
    let ids: Vec<String> = units
        .iter()
        .map(|&i| r.source[i].map_or_else(|| format!("run {i}"), |s| s.to_string()))
        .collect();
    let of: Vec<(&str, &[String])> = units
        .iter()
        .map(|&i| (r.cwd[i].as_str(), r.argv[i].as_slice()))
        .collect();
    let variants = crate::summary::variants(&ids, &of, &project);
    r.options = (0..r.run.len())
        .map(|i| crate::summary::options_of(&r.cwd[i], &r.argv[i], &project))
        .collect();
    r.variant = vec![None; r.run.len()];
    for (&i, v) in units.iter().zip(variants) {
        r.variant[i] = v;
    }
    writer.write(Runs::NAME, dims.runs.batch())?;

    let mut unmeasured = UnmeasuredCompilers::default();
    for c in &info.unmeasured_compilers {
        unmeasured.version.push(c.version.clone());
        unmeasured.target.push(c.target.clone());
        unmeasured.reason.push(c.reason.clone());
    }
    writer.write(UnmeasuredCompilers::NAME, unmeasured.batch())?;
    let unreadable_count = unreadable.path.len();
    writer.write(UnreadableRecords::NAME, unreadable.batch())?;

    let (exit_code, exit_signal) = match info.exit {
        Some(crate::summary::SessionExit::Code(c)) => (Some(c), None),
        Some(crate::summary::SessionExit::Signal(s)) => (None, Some(s)),
        None => (None, None),
    };
    let build = Build {
        command: vec![info.command.clone()],
        cwd: vec![info.cwd.clone()],
        wall_ns: vec![end_ns.map_or(0, |e| ns(e.saturating_sub(info.start_ns)))],
        finished: vec![info.end_ns.is_some()],
        busy_ns: vec![ns(sweep.busy_ns)],
        max_parallelism: vec![sweep.max_parallelism as i32],
        max_concurrent_rss_bytes: vec![ns(sweep.max_concurrent_rss)],
        runs_wall_ns: vec![ns(sweep.total_ns)],
        started_at: vec![info.started_at as i64],
        exit_code: vec![exit_code],
        exit_signal: vec![exit_signal],
        cpus: vec![info.host.cpus as i32],
        ccache: vec![info.ccache],
        timevars: vec![info.timevars.clone()],
        sources_root: vec![root.map(|p| p.display().to_string())],
        gnumonic_version: vec![env!("GNUMONIC_VERSION").to_owned()],
        schema: vec![super::SCHEMA.to_owned()],
    };
    writer.write(Build::NAME, build.batch())?;
    writer.finish()?;
    Ok(Ingested {
        runs: runs.len(),
        unreadable: unreadable_count,
    })
}

/// A table's file, written as its rows come.
struct Writer {
    dir: PathBuf,
    open: HashMap<&'static str, ArrowWriter<fs::File>>,
}

impl Writer {
    fn new(dir: &Path) -> Self {
        Writer {
            dir: dir.to_owned(),
            open: HashMap::new(),
        }
    }

    fn write(&mut self, name: &'static str, batch: RecordBatch) -> Result<()> {
        if !self.open.contains_key(name) {
            let path = self.dir.join(format!("{name}.parquet"));
            let props = WriterProperties::builder()
                .set_compression(Compression::ZSTD(ZstdLevel::try_new(3)?))
                .build();
            let file = fs::File::create(&path)
                .with_context(|| format!("cannot write {}", path.display()))?;
            self.open.insert(
                name,
                ArrowWriter::try_new(file, batch.schema(), Some(props))?,
            );
        }
        let writer = self.open.get_mut(name).expect("opened");
        writer.write(&batch)?;
        Ok(())
    }

    fn finish(self) -> Result<()> {
        for (_, writer) in self.open {
            writer.close()?;
        }
        Ok(())
    }
}

fn ns(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// A time of a run, from the start of the build.
fn at(t: u64, build_start: u64) -> i64 {
    t as i64 - build_start as i64
}

fn file_id(path: &str) -> i64 {
    Key::new().str("file").str(path).id()
}

/// Where the preprocessor found a file: of a system directory (whichever),
/// of a searched directory, or beside the sources; in this order of
/// preference, where runs differ as many times.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Found {
    Dir(String),
    Beside,
    System(String),
}

/// A path as a compiler saw it, absolute and normalized; what is not a file
/// as it is.
fn absolute(cwd: &str, path: &str) -> String {
    if path.is_empty() || is_pseudo_file(path) {
        return path.to_owned();
    }
    normalize(&Path::new(cwd).join(path)).display().to_string()
}

/// What is the same over the build, as seen so far.
#[derive(Default)]
struct Dims {
    /// path, bytes
    files: HashMap<i64, (String, Option<i64>)>,
    /// Where runs found each file, and how many.
    found: HashMap<i64, HashMap<Found, u32>>,
    functions: Functions,
    function_ids: HashSet<i64>,
    templates: Templates,
    template_ids: HashSet<i64>,
    instances: Instances,
    instance_ids: HashSet<i64>,
    compilers: Compilers,
    compiler_ids: HashSet<i64>,
    /// Written at the end, with what tells compiles of a source apart.
    runs: Runs,
    passes: PassDims,
}

/// The pipeline's nodes, in the order they are first seen.
#[derive(Default)]
struct PassDims {
    index: HashMap<i64, usize>,
    nodes: Vec<PassNode>,
}

#[derive(Clone)]
struct PassNode {
    id: i64,
    parent: Option<i64>,
    name: String,
    occurrence: i32,
    pass_type: Option<String>,
}

impl PassDims {
    fn add(&mut self, node: PassNode) {
        if !self.index.contains_key(&node.id) {
            self.index.insert(node.id, self.nodes.len());
            self.nodes.push(node);
        }
    }

    fn tables(&self) -> (PassNodes, PassClosure) {
        let parents: Vec<Option<usize>> = self
            .nodes
            .iter()
            .map(|n| n.parent.and_then(|p| self.index.get(&p).copied()))
            .collect();
        let walk = Walk::new(&parents);
        let mut nodes = PassNodes::default();
        for (i, n) in self.nodes.iter().enumerate() {
            nodes.pass.push(n.id);
            nodes.parent.push(n.parent);
            nodes.name.push(n.name.clone());
            nodes.occurrence.push(n.occurrence);
            nodes.pass_type.push(n.pass_type.clone());
            nodes.depth.push(walk.depth[i]);
            nodes.pre.push(walk.pre[i]);
            nodes.post.push(walk.post[i]);
        }
        let mut closure = PassClosure::default();
        walk.closure(&parents, |a, n, d| {
            closure.ancestor.push(self.nodes[a].id);
            closure.pass.push(self.nodes[n].id);
            closure.distance.push(d);
        });
        (nodes, closure)
    }
}

/// A record's rows.
#[derive(Default)]
struct Rows {
    check: bool,
    source: Option<String>,
    runs: Runs,
    phases: RunPhases,
    hooks: PluginHooks,
    gc: GcEvents,
    health: RunHealth,
    timevars: Timevars,
    include_nodes: IncludeNodes,
    include_closure: IncludeClosure,
    directives: IncludeDirectives,
    reach: IncludeReach,
    functions: RunFunctions,
    function_passes: FunctionPasses,
    inlinings: Inlinings,
    passes: RunPasses,
    instances: RunInstances,
    requests: RequestNodes,
    request_closure: RequestClosure,
    // Of the dimensions.
    files: Vec<(i64, String, Option<i64>)>,
    /// Where the preprocessor found each file it read, the source too: the
    /// deepest searched directory that has it, and whether that is a system
    /// one; none beside the sources.
    found: Vec<(i64, Found)>,
    dim_functions: Functions,
    dim_templates: Templates,
    dim_instances: Instances,
    dim_passes: Vec<PassNode>,
    compiler: Compilers,
}

impl Rows {
    fn file(&mut self, path: String, bytes: Option<i64>) -> i64 {
        let id = file_id(&path);
        self.files.push((id, path, bytes));
        id
    }

    fn write(self, w: &mut Writer, dims: &mut Dims) -> Result<()> {
        dims.runs.append(self.runs);
        w.write(RunPhases::NAME, self.phases.batch())?;
        w.write(PluginHooks::NAME, self.hooks.batch())?;
        w.write(GcEvents::NAME, self.gc.batch())?;
        w.write(RunHealth::NAME, self.health.batch())?;
        w.write(Timevars::NAME, self.timevars.batch())?;
        w.write(IncludeNodes::NAME, self.include_nodes.batch())?;
        w.write(IncludeClosure::NAME, self.include_closure.batch())?;
        w.write(IncludeDirectives::NAME, self.directives.batch())?;
        w.write(IncludeReach::NAME, self.reach.batch())?;
        w.write(RunFunctions::NAME, self.functions.batch())?;
        w.write(FunctionPasses::NAME, self.function_passes.batch())?;
        w.write(Inlinings::NAME, self.inlinings.batch())?;
        w.write(RunPasses::NAME, self.passes.batch())?;
        w.write(RunInstances::NAME, self.instances.batch())?;
        w.write(RequestNodes::NAME, self.requests.batch())?;
        w.write(RequestClosure::NAME, self.request_closure.batch())?;

        for (id, path, bytes) in self.files {
            let entry = dims.files.entry(id).or_insert((path, None));
            entry.1 = entry.1.max(bytes);
        }
        for (id, found) in self.found {
            *dims.found.entry(id).or_default().entry(found).or_default() += 1;
        }
        let f = self.dim_functions;
        for i in 0..f.function.len() {
            if dims.function_ids.insert(f.function[i]) {
                let d = &mut dims.functions;
                d.function.push(f.function[i]);
                d.exact.push(f.exact[i]);
                d.name.push(f.name[i].clone());
                d.template.push(f.template[i]);
                d.file.push(f.file[i]);
                d.line.push(f.line[i]);
                d.end_line.push(f.end_line[i]);
                d.body_kind.push(f.body_kind[i].clone());
                d.declared_inline.push(f.declared_inline[i]);
            }
        }
        let t = self.dim_templates;
        for i in 0..t.template.len() {
            if dims.template_ids.insert(t.template[i]) {
                let d = &mut dims.templates;
                d.template.push(t.template[i]);
                d.name.push(t.name[i].clone());
                d.is_template.push(t.is_template[i]);
                d.file.push(t.file[i]);
            }
        }
        let n = self.dim_instances;
        for i in 0..n.instance.len() {
            if dims.instance_ids.insert(n.instance[i]) {
                let d = &mut dims.instances;
                d.instance.push(n.instance[i]);
                d.kind.push(n.kind[i].clone());
                d.template.push(n.template[i]);
                d.name.push(n.name[i].clone());
                d.arguments.push(n.arguments[i].clone());
                d.file.push(n.file[i]);
                d.line.push(n.line[i]);
            }
        }
        for node in self.dim_passes {
            dims.passes.add(node);
        }
        let c = self.compiler;
        if dims.compiler_ids.insert(c.compiler[0]) {
            dims.compilers.append(c);
        }
        Ok(())
    }
}

/// The rows of a record, as run `run`.
fn rows(run: i32, r: &Invocation, build_start: u64, share_ns: i64) -> Rows {
    let mut rows = Rows {
        check: crate::checks::is_check(&r.process.cwd),
        ..Rows::default()
    };
    let cwd = r.process.cwd.as_str();

    // The run.
    let source = source_path(cwd, r.unit.main_input.as_deref()).map(|p| p.display().to_string());
    let source_id = source.clone().map(|s| rows.file(s, None));
    rows.source = source;
    let pch = Pch::new(cwd, &r.process.argv);
    let pch_makes = pch
        .header()
        .map(|h| rows.file(h.display().to_string(), None));
    let compiler = Key::new()
        .str("compiler")
        .str(&r.gcc.version)
        .str(r.gcc.revision.as_deref().unwrap_or(""))
        .str(r.gcc.frontend.as_deref().unwrap_or(""))
        .id();
    rows.compiler = Compilers {
        compiler: vec![compiler],
        version: vec![r.gcc.version.clone()],
        revision: vec![r.gcc.revision.clone()],
        frontend: vec![r.gcc.frontend.clone()],
    };
    let req = r.requests.as_ref();
    let scale = crate::requests::scale(r);
    let w = &mut rows.runs;
    w.run.push(run);
    w.kind
        .push(if rows.check { "check" } else { "unit" }.to_owned());
    w.source.push(source_id);
    w.pch_makes.push(pch_makes);
    w.cwd.push(cwd.to_owned());
    w.argv.push(r.process.argv.clone());
    w.compiler.push(compiler);
    w.language.push(r.gcc.language.clone());
    w.pid.push(r.process.pid);
    w.ppid.push(r.process.ppid);
    w.start_ns.push(at(r.time.start_ns, build_start));
    w.end_ns.push(at(r.time.end_ns, build_start));
    w.user_ns.push(ns(r.time.user_ns));
    w.sys_ns.push(ns(r.time.sys_ns));
    w.peak_rss_bytes.push(ns(r.memory.peak_rss_bytes));
    w.errors.push(r.status.errors);
    w.share_ns.push(share_ns);
    w.gc_ns.push(ns(r.gc.wall_ns));
    w.requests.push(req.is_some());
    let timevars = r.timevars();
    w.timevars.push(
        match &timevars {
            Err(_) => "unread",
            Ok(t) if t.is_empty() => "none",
            Ok(_) => "read",
        }
        .to_owned(),
    );
    let rest = crate::requests::rest_ns(r);
    let sampled_outside: u64 = req.map_or(0, |q| q.nodes.iter().map(|n| n.4).sum());
    w.front_rest_ns.push(ns(rest));
    w.undivided_ns
        .push(if sampled_outside == 0 { ns(rest) } else { 0 });
    w.samples.push(req.map_or(0, |q| ns(q.samples)));
    w.samples_lexing_ns.push(req.map_or(0, |q| ns(q.lexing_ns)));
    w.samples_lost_ns.push(req.map_or(0, |q| ns(q.lost_ns)));
    w.front_scale.push(scale);

    // Phases and what is not in them.
    let bounds = r.phase_bounds();
    let gc = r.gc_by_phase();
    let own = r.own_by_phase();
    for (i, (phase, time)) in r.phases().into_iter().enumerate() {
        let p = &mut rows.phases;
        p.run.push(run);
        p.phase.push(phase.name().to_owned());
        p.phase_order.push(i as i32);
        p.start_ns.push(at(bounds[i], build_start));
        p.ns.push(ns(time));
        p.gc_ns.push(ns(gc[i].1));
        p.own_ns.push(ns(own[i].1));
        debug_assert_eq!(phase, Phase::ALL[i]);
    }
    for (what, count, time) in &r.own.hooks {
        rows.hooks.run.push(run);
        rows.hooks.what.push(what.clone());
        rows.hooks.count.push(ns(*count));
        rows.hooks.ns.push(ns(*time));
    }
    for &(start, time) in &r.gc.events {
        rows.gc.run.push(run);
        rows.gc.start_ns.push(at(start, build_start));
        rows.gc.ns.push(ns(time));
    }
    let d = &r.diagnostics;
    let h = &mut rows.health;
    h.run.push(run);
    h.markers_without_pass.push(ns(d.markers_without_pass));
    h.stale_pass_frames.push(ns(d.stale_pass_frames));
    h.bodies_unmatched.push(ns(d.bodies_unmatched));
    h.bodies_dropped.push(ns(d.bodies_dropped));
    h.bodies_dropped_ns.push(ns(d.bodies_dropped_ns));
    h.bodies_open.push(ns(d.bodies_open));
    h.timer_owned.push(d.timer_owned);
    h.finish_ns.push(ns(d.finish_ns));
    if let Ok(timevars) = timevars {
        timevar_rows(run, &timevars, None, &mut rows.timevars);
    }

    includes(run, r, &mut rows);
    let pass_ids = passes(run, r, &mut rows);
    let defined = functions(run, r, &pass_ids, &mut rows);
    let bodies = Bodies::of(r, &defined);
    let places = requests(run, r, scale, &bodies, &mut rows);
    placement(r, &defined, &places, &mut rows.functions);
    rows
}

/// The bodies of a run's functions by file: (first line, last line, function,
/// whether it is a template's instance).
struct Bodies(HashMap<i64, Vec<(i64, i64, i64, bool)>>);

impl Bodies {
    fn of(r: &Invocation, defined: &[(i64, Option<i64>)]) -> Self {
        let mut by_file: HashMap<i64, Vec<(i64, i64, i64, bool)>> = HashMap::new();
        for (f, &(id, file)) in r.functions.iter().zip(defined) {
            let (Some(body), Some(file)) = (f.body, file) else {
                continue;
            };
            if body.end_line >= f.line {
                let instance = body.kind == BodyKind::Instance;
                by_file
                    .entry(file)
                    .or_default()
                    .push((f.line, body.end_line, id, instance));
            }
        }
        for list in by_file.values_mut() {
            list.sort_unstable();
            list.dedup();
        }
        Bodies(by_file)
    }

    /// The innermost function whose body a line is in; of bodies alike, one
    /// that is not an instance.
    fn around(&self, file: i64, line: i64) -> Option<i64> {
        self.0
            .get(&file)?
            .iter()
            .filter(|b| b.0 <= line && line <= b.1)
            .min_by_key(|b| (b.1 - b.0, b.3, std::cmp::Reverse(b.0)))
            .map(|b| b.2)
    }
}

/// Of each request node: the place at the top of its way, the function around
/// it, and whether an instance is on the way.
#[derive(Default)]
struct Places {
    file: Vec<Option<i64>>,
    line: Vec<Option<i32>>,
    function: Vec<Option<i64>>,
    on_instance: Vec<bool>,
}

/// Where each function's body and optimization are told (see run_functions).
fn placement(
    r: &Invocation,
    defined: &[(i64, Option<i64>)],
    places: &Places,
    t: &mut RunFunctions,
) {
    let requests = &r.functions.requests;
    let request = |i: usize| usize::try_from(requests.get(i).copied().unwrap_or(-1)).ok();
    // Of each function, the row it is placed by: where it is requested, or its
    // body; a copy GCC made of it, which has neither, is where its function is.
    let mut main: HashMap<i64, usize> = HashMap::new();
    for first in [true, false] {
        for (i, f) in r.functions.iter().enumerate() {
            let by = match first {
                true => request(i).is_some(),
                false => f.body.is_some(),
            };
            if by {
                main.entry(defined[i].0).or_insert(i);
            }
        }
    }
    let base = t.placed_file.len();
    for (i, f) in r.functions.iter().enumerate() {
        let (mut file, mut line, mut function, mut itself) = (None, None, None, false);
        if f.body.is_some() || f.passes_ns > 0 {
            let at = main.get(&defined[i].0).copied().unwrap_or(i);
            // A copy came the way its function did.
            if at != i && f.body.is_none() && request(i).is_none() {
                t.request_node[base + i] = request(at).and_then(|n| i32::try_from(n).ok());
            }
            match request(at).filter(|&n| n < places.file.len()) {
                Some(n) => {
                    file = places.file[n];
                    itself = !places.on_instance[n];
                    if places.on_instance[n] {
                        line = places.line[n];
                        function = places.function[n];
                    }
                }
                None => {
                    file = defined[at].1;
                    function = Some(defined[at].0);
                    itself = true;
                }
            }
        }
        t.placed_file.push(file);
        t.placed_line.push(line);
        t.placed_function.push(function);
        t.placed_itself.push(itself && file.is_some());
    }
}

fn timevar_rows(run: i32, list: &[Timevar], parent: Option<i32>, out: &mut Timevars) {
    for t in list {
        let node = out.node.len() as i32;
        out.run.push(run);
        out.node.push(node);
        out.parent.push(parent);
        out.name.push(t.name.clone());
        out.incl_wall_ns.push(ns(t.wall_ns));
        out.ggc_bytes.push(ns(t.ggc_bytes));
        timevar_rows(run, &t.children, Some(node), out);
    }
}

fn includes(run: i32, r: &Invocation, rows: &mut Rows) {
    let Some(inc) = &r.includes else { return };
    let cwd = r.process.cwd.as_str();
    let paths: Vec<String> = inc.files.iter().map(|f| absolute(cwd, &f.path)).collect();
    // The deepest searched directory that has a file.
    let dirs: Vec<(std::path::PathBuf, bool)> = inc
        .search_path
        .iter()
        .map(|(dir, system)| (normalize(&Path::new(cwd).join(dir)), *system != 0))
        .collect();
    let found = |path: &str| {
        let path = Path::new(path);
        let deepest = dirs
            .iter()
            .filter(|(dir, _)| path.starts_with(dir))
            .max_by_key(|(dir, _)| dir.components().count());
        match deepest {
            Some((dir, true)) => Found::System(dir.display().to_string()),
            Some((dir, false)) => Found::Dir(dir.display().to_string()),
            None => Found::Beside,
        }
    };
    for path in rows.source.iter().chain(&paths) {
        if !path.is_empty() && !is_pseudo_file(path) {
            rows.found.push((file_id(path), found(path)));
        }
    }
    let ids: Vec<i64> = inc
        .files
        .iter()
        .zip(&paths)
        .map(|(f, p)| rows.file(p.clone(), f.bytes.map(ns)))
        .collect();
    let parents: Vec<Option<usize>> = inc
        .nodes
        .iter()
        .map(|n| usize::try_from(n.1).ok())
        .collect();
    let mut children_ns = vec![0u64; inc.nodes.len()];
    for (n, p) in inc.nodes.iter().zip(&parents) {
        if let Some(p) = p.filter(|&p| p < children_ns.len()) {
            children_ns[p] += n.2;
        }
    }
    let walk = Walk::new(&parents);
    let t = &mut rows.include_nodes;
    for (i, &(file, _, incl)) in inc.nodes.iter().enumerate() {
        let f = inc.files.get(file);
        t.run.push(run);
        t.node.push(i as i32);
        t.parent.push(parents[i].map(|p| p as i32));
        t.file
            .push(ids.get(file).copied().unwrap_or_else(|| file_id("?")));
        t.own_ns.push(ns(incl.saturating_sub(children_ns[i])));
        t.incl_ns.push(ns(incl));
        t.found_in
            .push(f.and_then(|f| f.found_in.as_ref()).map(|d| d.to_string()));
        t.system.push(f.is_some_and(|f| f.system));
        t.depth.push(walk.depth[i]);
        t.pre.push(walk.pre[i]);
        t.post.push(walk.post[i]);
    }
    let c = &mut rows.include_closure;
    walk.closure(&parents, |a, n, d| {
        c.run.push(run);
        c.ancestor.push(a as i32);
        c.node.push(n as i32);
        c.distance.push(d);
    });

    // Directives, and what is below each file along them.
    let mut next: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut read: Vec<i64> = ids.clone();
    for e in crate::include_graph::edges(r) {
        let from = rows.file(e.from.display().to_string(), None);
        let to = e.to.map(|t| rows.file(t.display().to_string(), None));
        let d = &mut rows.directives;
        d.run.push(run);
        d.from_file.push(from);
        d.line.push(e.line as i32);
        d.directive.push(e.directive);
        d.spelled.push(e.name);
        d.angle.push(e.angle);
        d.to_file.push(to);
        d.read.push(e.read);
        d.node.push(e.node.map(|n| n as i32));
        read.push(from);
        if let Some(to) = to.filter(|&to| to != from) {
            next.entry(from).or_default().push(to);
        }
    }
    read.sort_unstable();
    read.dedup();
    for list in next.values_mut() {
        list.sort_unstable();
        list.dedup();
    }
    let mut seen: HashSet<i64> = HashSet::new();
    let mut stack: Vec<i64> = Vec::new();
    for &file in &read {
        seen.clear();
        stack.clear();
        stack.push(file);
        seen.insert(file);
        while let Some(at) = stack.pop() {
            for &to in next.get(&at).into_iter().flatten() {
                if seen.insert(to) {
                    stack.push(to);
                }
            }
        }
        let mut below: Vec<i64> = seen.iter().copied().collect();
        below.sort_unstable();
        for b in below {
            rows.reach.run.push(run);
            rows.reach.file.push(file);
            rows.reach.below.push(b);
        }
    }
}

/// The pass of each of the record's passes.
fn passes(run: i32, r: &Invocation, rows: &mut Rows) -> Vec<i64> {
    let mut ids: Vec<i64> = Vec::with_capacity(r.passes.len());
    let mut seen: HashMap<(i64, &str), i32> = HashMap::new();
    for p in &r.passes {
        // Parents come before their nested passes in a record.
        let parent = match usize::try_from(p.parent).ok().and_then(|i| ids.get(i)) {
            Some(&id) => id,
            None => {
                let name = crate::pass_tree::list_name(&p.list);
                let id = Key::new().str("pass list").str(name).id();
                rows.dim_passes.push(PassNode {
                    id,
                    parent: None,
                    name: name.to_owned(),
                    occurrence: 1,
                    pass_type: None,
                });
                id
            }
        };
        let occurrence = seen.entry((parent, &p.name)).or_default();
        *occurrence += 1;
        let id = Key::new()
            .str("pass")
            .int(parent)
            .str(&p.name)
            .int(i64::from(*occurrence))
            .id();
        rows.dim_passes.push(PassNode {
            id,
            parent: Some(parent),
            name: p.name.clone(),
            occurrence: *occurrence,
            pass_type: Some(p.kind.clone()),
        });
        ids.push(id);
        let t = &mut rows.passes;
        t.run.push(run);
        t.pass.push(id);
        t.instance.push(p.instance);
        t.count.push(ns(p.count));
        t.self_ns.push(ns(p.self_ns));
        t.gc_ns.push(ns(p.gc_ns));
        t.incl_ns.push(ns(p.inclusive_ns));
    }
    ids
}

/// The function of each of the record's functions.
/// The function of each of the record's functions, and the file it is defined in.
fn functions(
    run: i32,
    r: &Invocation,
    pass_ids: &[i64],
    rows: &mut Rows,
) -> Vec<(i64, Option<i64>)> {
    let cwd = r.process.cwd.as_str();
    let mut ids = Vec::with_capacity(r.functions.list.len());
    let mut defined = Vec::with_capacity(r.functions.list.len());
    let mut paths: HashMap<&str, (String, i64)> = HashMap::new();
    for (row, f) in r.functions.iter().enumerate() {
        let file = f.file.map(|path| {
            paths
                .entry(path)
                .or_insert_with(|| {
                    let abs = absolute(cwd, path);
                    let id = file_id(&abs);
                    (abs, id)
                })
                .clone()
        });
        if let Some((path, _)) = &file {
            rows.file(path.clone(), None);
        }
        let name = strip_clone_suffix(f.name);
        let id = Key::new()
            .str("function")
            .str(&identity(&f, file.as_ref().map(|(p, _)| p.as_str())))
            .id();
        ids.push(id);
        let (template_name, is_template) = group_key(name);
        let template = Key::new().str("template").str(&template_name).id();
        let file_id = file.as_ref().map(|(_, id)| *id);
        defined.push((id, file_id));
        let d = &mut rows.dim_functions;
        d.function.push(id);
        d.exact.push(f.identity.is_some());
        d.name.push(name.to_owned());
        d.template.push(template);
        d.file.push(file_id);
        d.line.push(f.line as i32);
        d.end_line
            .push(f.body.map(|b| b.end_line as i32).filter(|&l| l > 0));
        d.body_kind.push(f.body.map(|b| b.kind.name().to_owned()));
        d.declared_inline.push(f.declared_inline);
        let t = &mut rows.dim_templates;
        t.template.push(template);
        t.name.push(template_name);
        t.is_template.push(is_template);
        t.file.push(file_id);

        let main_ns: u64 = f
            .pass_times
            .iter()
            .filter(|(p, _)| r.passes.get(*p).is_some_and(|p| p.list == "rest"))
            .map(|(_, t)| t)
            .sum();
        let t = &mut rows.functions;
        t.run.push(run);
        t.row.push(row as i32);
        t.function.push(id);
        t.asm_name.push(f.asm_name.map(str::to_owned));
        t.clone_suffix
            .push((name.len() < f.name.len()).then(|| f.name[name.len()..].to_owned()));
        t.file.push(file_id);
        t.line.push(f.line as i32);
        t.end_line
            .push(f.body.map(|b| b.end_line as i32).filter(|&l| l > 0));
        t.passes_ns.push(ns(f.passes_ns));
        t.main_ns.push(ns(main_ns));
        t.body_ns.push(f.body.map(|b| ns(b.self_ns)));
        t.incl_body_ns.push(f.body.map(|b| ns(b.inclusive_ns)));
        t.body_kind.push(f.body.map(|b| b.kind.name().to_owned()));
        t.body_clone.push(f.body.map(|b| b.clone));
        t.insns.push(ns(f.code.insns));
        t.inlined_copies.push(ns(f.code.inlined_copies));
        t.inlined_insns.push(ns(f.code.inlined_insns));
        t.comdat.push(f.comdat);
        t.public.push(f.public);
        t.everywhere.push(f.everywhere);
        t.request_node.push(
            r.functions
                .requests
                .get(row)
                .and_then(|&n| i32::try_from(n).ok())
                .filter(|&n| n >= 0),
        );
        for &(pass, time) in f.pass_times {
            let p = &mut rows.function_passes;
            p.run.push(run);
            p.row.push(row as i32);
            p.function.push(id);
            p.pass.push(pass_ids.get(pass).copied().unwrap_or_default());
            p.ns.push(ns(time));
        }
    }
    for (row, f) in r.functions.iter().enumerate() {
        for &(from, copies, insns) in f.inlined {
            let Some(&from_id) = ids.get(from) else {
                continue;
            };
            let t = &mut rows.inlinings;
            t.run.push(run);
            t.into_row.push(row as i32);
            t.from_row.push(from as i32);
            t.into_function.push(ids[row]);
            t.from_function.push(from_id);
            t.copies.push(ns(copies));
            t.insns.push(ns(insns));
        }
    }
    defined
}

/// What an instance is told by, and what it is.
struct Instance {
    id: i64,
    kind: &'static str,
    template: i64,
    /// The template's name, and whether it is one.
    template_name: String,
    is_template: bool,
    name: String,
    arguments: String,
    file: Option<i64>,
    line: i64,
}

fn instance(
    kind: usize,
    name_key: Key,
    // A name whose template it is of.
    of: &str,
    name: String,
    arguments: String,
    (file, line): (Option<i64>, i64),
) -> Instance {
    const KINDS: [&str; 4] = ["function", "class", "match", "variable"];
    // A class is told by what it is alone, not where.
    let place = match kind {
        1 => (None, 0),
        _ => (file, line),
    };
    let (template_name, is_template) = group_key(of);
    Instance {
        id: name_key.int(kind as i64).opt(place.0).int(place.1).id(),
        kind: KINDS[kind],
        template: Key::new().str("template").str(&template_name).id(),
        template_name,
        is_template,
        name,
        arguments,
        file,
        line,
    }
}

fn requests(run: i32, r: &Invocation, scale: f64, bodies: &Bodies, rows: &mut Rows) -> Places {
    let Some(req) = &r.requests else {
        return Places::default();
    };
    // What is outside of bodies is a part of the front end's rest.
    let sampled_outside: u64 = req.nodes.iter().map(|n| n.4).sum();
    let rest_scale = match sampled_outside {
        0 => 0.0,
        sampled => crate::requests::rest_ns(r) as f64 / sampled as f64,
    };
    let cwd = r.process.cwd.as_str();
    let files: Vec<i64> = req
        .files
        .iter()
        .map(|f| rows.file(absolute(cwd, f), None))
        .collect();
    let fn_file = |row: usize| -> Option<i64> {
        r.functions.list.get(row).and_then(|f| {
            usize::try_from(f.file)
                .ok()
                .and_then(|i| r.functions.files.get(i))
                .map(|p| file_id(&absolute(cwd, p)))
        })
    };
    // Template and place of each class template.
    let class_templates: Vec<(String, (Option<i64>, i64))> = req
        .class_templates
        .iter()
        .map(|(name, file, line)| {
            let file = (!file.is_empty()).then(|| file_id(&absolute(cwd, file)));
            (name.to_string(), (file, *line))
        })
        .collect();
    let class_of: HashMap<u64, usize> = req.classes.iter().map(|&(of, id)| (id, of)).collect();
    let add = |i: Instance, rows: &mut Rows| -> i64 {
        let d = &mut rows.dim_instances;
        d.instance.push(i.id);
        d.kind.push(i.kind.to_owned());
        d.template.push(i.template);
        d.name.push(i.name);
        d.arguments.push(i.arguments);
        d.file.push(i.file);
        d.line.push(i.line as i32);
        let t = &mut rows.dim_templates;
        t.template.push(i.template);
        t.name.push(i.template_name);
        t.is_template.push(i.is_template);
        t.file.push(i.file);
        i.id
    };

    // What each item is.
    let mut items: Vec<Option<i64>> = Vec::with_capacity(req.items.len());
    for item in &req.items {
        let kind = match item.kind {
            RequestKind::Function => 0,
            RequestKind::Class => 1,
            RequestKind::Template => 2,
            RequestKind::Variable => 3,
            RequestKind::Place | RequestKind::File => {
                items.push(None);
                continue;
            }
        };
        let file = usize::try_from(item.file)
            .ok()
            .and_then(|f| files.get(f).copied());
        let row = usize::try_from(item.function)
            .ok()
            .filter(|&f| f < r.functions.list.len());
        let class = class_of.get(&item.identity).copied();
        let (name_key, name) = match row {
            Some(f) => {
                let name = strip_clone_suffix(&r.functions.list[f].name).to_owned();
                (Key::new().str("function").str(&name), name)
            }
            None if item.identity != 0 => (
                Key::new().str("class").int(item.identity as i64),
                item.name.to_string(),
            ),
            None if item.arguments.is_empty() => (
                Key::new().str("named").str(&item.name),
                item.name.to_string(),
            ),
            None => {
                let template = group_key(&item.name).0;
                let key = format!("{template} with <{}>", item.arguments);
                (Key::new().str("match").str(&key), item.name.to_string())
            }
        };
        let template = match (row, class) {
            (Some(_), _) => name.clone(),
            (None, Some(of)) => class_templates[of].0.clone(),
            _ => item.name.to_string(),
        };
        let place = match (row, class) {
            (Some(f), _) => (fn_file(f), r.functions.list[f].line),
            (_, Some(of)) => class_templates[of].1,
            _ => (file, item.line),
        };
        let i = instance(
            kind,
            name_key,
            &template,
            name,
            item.arguments.to_string(),
            place,
        );
        items.push(Some(add(i, rows)));
    }

    // The instances the run made: functions of templates with a body, and the
    // classes and variables GCC lists.
    let mut made: Vec<i64> = Vec::new();
    for (row, f) in r.functions.iter().enumerate() {
        let request = r.functions.requests.get(row).copied().unwrap_or(-1);
        let of_template = match f.body.map(|b| b.kind) {
            Some(BodyKind::Instance) => true,
            Some(BodyKind::Other) => request >= 0,
            _ => false,
        };
        if !of_template {
            continue;
        }
        let name = strip_clone_suffix(f.name).to_owned();
        let key = Key::new().str("function").str(&name);
        let i = instance(
            0,
            key,
            &name.clone(),
            name,
            String::new(),
            (fn_file(row), f.line),
        );
        made.push(add(i, rows));
    }
    for &(of, id) in &req.classes {
        let (template, place) = class_templates[of].clone();
        let name = req
            .class_templates
            .get(of)
            .map_or(String::new(), |t| t.0.to_string());
        let i = instance(
            1,
            Key::new().str("class").int(id as i64),
            &template,
            name,
            String::new(),
            place,
        );
        made.push(add(i, rows));
    }
    for &item in &req.instances {
        made.extend(items.get(item).copied().flatten());
    }
    made.sort_unstable();
    made.dedup();
    for id in made {
        rows.instances.run.push(run);
        rows.instances.instance.push(id);
    }
    let template_of: HashMap<i64, i64> = rows
        .dim_instances
        .instance
        .iter()
        .copied()
        .zip(rows.dim_instances.template.iter().copied())
        .collect();

    // The trees of requests.
    let parents: Vec<Option<usize>> = req
        .nodes
        .iter()
        .map(|n| usize::try_from(n.0).ok())
        .collect();
    let walk = Walk::new(&parents);
    let n = req.nodes.len();
    let mut path_ids = vec![0i64; n];
    let mut fold = vec![0i32; n];
    // What folds with the same above it: a template, or a place.
    let mut fold_keys: Vec<Option<i64>> = vec![None; n];
    let mut places = Places {
        file: vec![None; n],
        line: vec![None; n],
        function: vec![None; n],
        on_instance: vec![false; n],
    };
    // Parents come first.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| walk.pre[i]);
    for i in order {
        let (_, item, cpu, samples, outside_cpu, outside_samples) = req.nodes[i];
        let it = &req.items[item];
        let what = it.kind.name();
        let instance = items.get(item).copied().flatten();
        let place = matches!(it.kind, RequestKind::Place | RequestKind::File);
        let file = place
            .then(|| {
                usize::try_from(it.file)
                    .ok()
                    .and_then(|f| files.get(f).copied())
            })
            .flatten();
        let line = place.then_some(it.line as i32);
        let item_key = match instance {
            Some(id) => Key::new().str("instance").int(id),
            None => Key::new().str(what).opt(file).int(it.line),
        };
        let parent = parents[i].filter(|&p| p < n);
        let path = parent.map_or(0, |p| path_ids[p]);
        path_ids[i] = Key::new().int(path).int(item_key.id()).id();
        fold_keys[i] = match (instance, it.kind) {
            (Some(id), _) => template_of.get(&id).copied(),
            (None, RequestKind::Place) => Some(item_key.id()),
            _ => None,
        };
        fold[i] = match parent {
            Some(p) if fold_keys[i].is_some() && fold_keys[p] == fold_keys[i] => fold[p],
            _ => i as i32,
        };
        match parent {
            Some(p) => {
                places.file[i] = places.file[p];
                places.line[i] = places.line[p];
                places.function[i] = places.function[p];
                places.on_instance[i] = places.on_instance[p] || instance.is_some();
            }
            None => {
                // The top of a way is a place, or else not in the source.
                places.file[i] = file;
                places.line[i] = file.and(line);
                places.function[i] = file.and_then(|f| bodies.around(f, it.line));
                places.on_instance[i] = instance.is_some();
            }
        }
        let t = &mut rows.requests;
        t.run.push(run);
        t.node.push(i as i32);
        t.parent.push(parent.map(|p| p as i32));
        t.what.push(what.to_owned());
        t.instance.push(instance);
        t.file.push(file);
        t.line.push(line);
        t.samples.push(ns(samples));
        t.cpu_ns.push(ns(cpu));
        t.est_ns.push((cpu as f64 * scale) as i64);
        t.outside_samples.push(ns(outside_samples));
        t.outside_cpu_ns.push(ns(outside_cpu));
        t.outside_est_ns
            .push((outside_cpu as f64 * rest_scale) as i64);
        t.place_file.push(places.file[i]);
        t.place_line.push(places.line[i]);
        t.place_function.push(places.function[i]);
        t.on_instance.push(places.on_instance[i]);
        t.depth.push(walk.depth[i]);
        t.pre.push(walk.pre[i]);
        t.post.push(walk.post[i]);
        t.path_id.push(path_ids[i]);
        t.root_node.push(walk.root[i] as i32);
        t.fold_node.push(fold[i]);
    }
    let c = &mut rows.request_closure;
    walk.closure(&parents, |a, n, d| {
        c.run.push(run);
        c.ancestor.push(a as i32);
        c.node.push(n as i32);
        c.distance.push(d);
    });
    places
}
