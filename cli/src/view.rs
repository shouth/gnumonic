// SPDX-License-Identifier: Apache-2.0
//
// The data embedded in the HTML report.
//
// The CLI does everything that depends on GCC's details or on all units at
// once: path normalization, phases, function identity and template keys,
// shares, unit labels. Those results become columns next to the raw rows.
// The page itself only groups and sums rows by these keys, sorts and filters,
// so that its numbers are defined exactly as in the text reports.

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;

use crate::body_tree::{Bodies, BodyLimits, BodyTrees};
use crate::functions::Functions;
use crate::headers::HeaderTotal;
use crate::include_graph::{ProjectGraph, ProjectGraphColumns};
use crate::invocation::{Invocation, Phase};
use crate::limits::{Limit, Limits};
use crate::pass_tree::{
    ByKey, FunctionPasses, PassFunctions, PassTree, UnitPasses, add_times, push_all,
};
use crate::paths::{display_path, in_project};
use crate::summary::{SessionExit, SessionInfo, Summary, UnmeasuredCompiler};

pub const VIEW_SCHEMA: &str = "gnumonic.view/2";

/// String table index; -1 for none.
type Sid = i64;

#[derive(Serialize)]
pub struct View<'a> {
    schema: &'static str,
    strings: Vec<String>,
    build: BuildView<'a>,
    /// In the order of `units.phases` rows.
    phases: Vec<PhaseView>,
    units: UnitColumns,
    /// Every function and template.
    groups: GroupColumns,
    functions: FunctionColumns,
    function_bodies: FunctionBodyColumns,
    /// Keys of optimized functions declared inline, also by being defined in
    /// a class or constexpr.
    inline_functions: Vec<Sid>,
    /// The front end's time in function bodies.
    body_tree: BodyTrees,
    #[serde(flatten)]
    passes: PassViews,
    includes: IncludeColumns,
    /// The includes the project's files have.
    project_graph: ProjectGraphColumns,
    headers: HeaderColumns,
    timevars: TimevarColumns,
    /// The limits the report was made with, by list (null: all).
    limits: Vec<(&'static str, Limit)>,
}

#[derive(Serialize)]
struct BuildView<'a> {
    command: &'a [String],
    exit: &'a Option<SessionExit>,
    project_root: String,
    ccache: bool,
    unmeasured: &'a [UnmeasuredCompiler],
    wall_ns: u64,
    cpus: usize,
    compiler_runs: usize,
    compiler_wall_ns: u64,
    compiler_cpu_ns: u64,
    compiler_busy_ns: u64,
    average_parallelism: f64,
    max_parallelism: usize,
    max_concurrent_rss_bytes: u64,
}

#[derive(Serialize)]
struct PhaseView {
    name: &'static str,
    description: &'static str,
    /// Whether passes run in it.
    optimization: bool,
}

/// One entry per unit, in record order; `unit` columns elsewhere index these.
#[derive(Serialize, Default)]
struct UnitColumns {
    source: Vec<Sid>,
    variant: Vec<Sid>,
    /// Relative to the start of the build.
    start_ns: Vec<u64>,
    end_ns: Vec<u64>,
    cpu_ns: Vec<u64>,
    peak_rss_bytes: Vec<u64>,
    /// Share of the build's wall time (each instant divided among the
    /// compilers running then).
    share_ns: Vec<u64>,
    errors: Vec<bool>,
    argv: Vec<Vec<Sid>>,
    /// The unit's compiler and options (index into option_sets); units of the
    /// same source and options are compiled the same.
    options: Vec<u32>,
    /// Options that describe the compile (see summary::compile_options).
    option_sets: Vec<Vec<Sid>>,
    /// phases[p][u]: time of phase p in unit u.
    phases: Vec<Vec<u64>>,
    /// gc_phases[p][u]: garbage collection that started in phase p.
    gc_phases: Vec<Vec<u64>>,
    /// own_phases[p][u]: the plugin's own time in phase p.
    own_phases: Vec<Vec<u64>>,
    /// Writing the plugin's record, after the unit's end.
    write_ns: Vec<u64>,
}

/// Functions with optimization time.
#[derive(Serialize, Default)]
struct FunctionColumns {
    unit: Vec<u32>,
    name: Vec<Sid>,
    /// The same function across units.
    key: Vec<Sid>,
    /// Template (arguments collapsed) or function name.
    group: Vec<Sid>,
    file: Vec<Sid>,
    line: Vec<i64>,
    passes_ns: Vec<u64>,
    /// The part of it in the passes of all_passes, where GCC optimizes a
    /// function and generates its code after looking at the whole unit.
    main_ns: Vec<u64>,
    /// The front end's time in its body in this unit (self).
    body_ns: Vec<u64>,
}

/// The front end's time in the bodies of functions with optimization time,
/// over all units, also those not optimizing them; functions that cannot be
/// told apart are not here.
#[derive(Serialize, Default)]
struct FunctionBodyColumns {
    key: Vec<Sid>,
    ns: Vec<u64>,
    units: Vec<u32>,
}

#[derive(Serialize, Default)]
struct GroupColumns {
    group: Vec<Sid>,
    is_template: Vec<bool>,
    file: Vec<Sid>,
    /// The front end's time in the bodies of its functions (not in a
    /// template's definition) over all units.
    front_end_ns: Vec<u64>,
    /// Units with a body of it or optimizing it.
    units: Vec<u32>,
    /// The part of the front end's and optimization time in functions that
    /// several units process.
    several_ns: Vec<u64>,
    /// Of those that no unit optimizes: the front end's time in each unit.
    by_unit: GroupUnitColumns,
}

#[derive(Serialize, Default)]
struct GroupUnitColumns {
    /// Row in GroupColumns.
    row: Vec<u32>,
    unit: Vec<u32>,
    ns: Vec<u64>,
}

/// Passes, on GCC's pipeline (see pass_tree).
#[derive(Serialize, Default)]
struct PassViews {
    /// The pipeline, one node per pass instance.
    pass_tree: PassTree,
    /// Each unit's passes on the tree: self time and runs of each node.
    unit_passes: UnitPasses,
    /// For each pass node, the functions with the most time in it, in each
    /// unit and over all units (unit -1), kept by the pass-functions limit.
    pass_functions: PassFunctions,
    /// The self time of each pass instance on each function (by identity
    /// key) in each unit, kept at every level by the function-passes limit.
    function_passes: FunctionPasses,
}

/// Included files, with what is below each along all #include directives.
#[derive(Serialize, Default)]
struct HeaderColumns {
    file: Vec<Sid>,
    bytes: Vec<Option<u64>>,
    /// The source of a unit that another one includes, not a header.
    source: Vec<bool>,
    /// Included by a unit's source or by a header of the project.
    from_project: Vec<bool>,
    /// Time preprocessing the file itself, summed over units.
    own_ns: Vec<u64>,
    /// With the files below it.
    below_ns: Vec<u64>,
    /// Files below it, in any unit.
    below_files: Vec<u32>,
    /// The times in each unit whose includes lead to it.
    by_unit: HeaderUnitColumns,
}

#[derive(Serialize, Default)]
struct HeaderUnitColumns {
    /// Row in HeaderColumns.
    row: Vec<u32>,
    unit: Vec<u32>,
    own_ns: Vec<u64>,
    below_ns: Vec<u64>,
}

#[derive(Serialize, Default)]
struct IncludeColumns {
    unit: Vec<u32>,
    file: Vec<Sid>,
    /// Parent node index within the unit, -1 for the main file.
    parent: Vec<i64>,
    preprocess_ns: Vec<u64>,
    /// A file of the project.
    project: Vec<bool>,
}

/// The timevars the reports list.
#[derive(Serialize, Default)]
struct TimevarColumns {
    unit: Vec<u32>,
    name: Vec<Sid>,
    wall_ns: Vec<u64>,
}

#[derive(Default)]
struct Strings {
    table: Vec<String>,
    index: HashMap<String, Sid>,
}

impl Strings {
    fn id(&mut self, s: &str) -> Sid {
        if let Some(&id) = self.index.get(s) {
            return id;
        }
        let id = self.table.len() as Sid;
        self.table.push(s.to_owned());
        self.index.insert(s.to_owned(), id);
        id
    }

    fn opt(&mut self, s: Option<&str>) -> Sid {
        s.map_or(-1, |s| self.id(s))
    }
}

pub fn build<'a>(
    session: &SessionInfo,
    records: &[Invocation],
    summary: &'a Summary,
    limits: &Limits,
) -> View<'a> {
    let mut strings = Strings::default();
    let functions = &summary.functions;
    let b = &summary.build;
    View {
        schema: VIEW_SCHEMA,
        build: BuildView {
            command: &summary.command,
            exit: &summary.exit,
            project_root: summary.project_root.display().to_string(),
            ccache: summary.ccache,
            unmeasured: &summary.unmeasured_compilers,
            wall_ns: b.wall_ns,
            cpus: b.cpus,
            compiler_runs: b.compiler_runs,
            compiler_wall_ns: b.compiler_wall_ns,
            compiler_cpu_ns: b.compiler_cpu_ns,
            compiler_busy_ns: b.compiler_busy_ns,
            average_parallelism: b.average_parallelism,
            max_parallelism: b.max_parallelism,
            max_concurrent_rss_bytes: b.max_concurrent_rss_bytes,
        },
        phases: Phase::ALL
            .iter()
            .map(|p| PhaseView {
                name: p.name(),
                description: p.description(),
                optimization: p.is_optimization(),
            })
            .collect(),
        units: units(session, records, summary, &mut strings),
        groups: groups(functions, &mut strings),
        functions: optimized_functions(records, functions, &mut strings),
        function_bodies: function_bodies(functions, &mut strings),
        inline_functions: inline_functions(records, functions, &mut strings),
        body_tree: body_tree(records, functions, limits, &mut strings),
        passes: passes(records, functions, limits, &mut strings),
        includes: includes(records, summary, &mut strings),
        project_graph: project_graph(records, summary, &mut strings),
        headers: headers(&summary.headers, &mut strings),
        timevars: timevars(records, &mut strings),
        limits: limits.resolved(),
        strings: strings.table,
    }
}

fn units(
    session: &SessionInfo,
    records: &[Invocation],
    summary: &Summary,
    strings: &mut Strings,
) -> UnitColumns {
    let mut c = UnitColumns {
        phases: vec![Vec::new(); Phase::ALL.len()],
        gc_phases: vec![Vec::new(); Phase::ALL.len()],
        own_phases: vec![Vec::new(); Phase::ALL.len()],
        ..Default::default()
    };
    let mut stats: Vec<_> = summary.units.iter().collect();
    stats.sort_by_key(|u| u.index);
    let mut option_index: HashMap<(String, Vec<Sid>), u32> = HashMap::new();
    for (r, stats) in records.iter().zip(stats) {
        let options: Vec<Sid> = crate::summary::compile_options(r, &summary.project_root)
            .iter()
            .map(|o| strings.id(o))
            .collect();
        let compiler = r.process.argv.first().cloned().unwrap_or_default();
        let set = *option_index
            .entry((compiler, options))
            .or_insert_with_key(|(_, options)| {
                c.option_sets.push(options.clone());
                c.option_sets.len() as u32 - 1
            });
        c.options.push(set);
        c.source.push(strings.id(&stats.source));
        c.variant.push(strings.opt(stats.variant.as_deref()));
        c.start_ns
            .push(r.time.start_ns.saturating_sub(session.start_ns));
        c.end_ns
            .push(r.time.end_ns.saturating_sub(session.start_ns));
        c.cpu_ns.push(r.time.user_ns + r.time.sys_ns);
        c.peak_rss_bytes.push(r.memory.peak_rss_bytes);
        c.share_ns.push(stats.attributed_ns);
        c.errors.push(r.status.errors);
        c.argv
            .push(r.process.argv.iter().map(|a| strings.id(a)).collect());
        for (rows, times) in [
            (&mut c.phases, r.phases()),
            (&mut c.gc_phases, r.gc_by_phase()),
            (&mut c.own_phases, r.own_by_phase()),
        ] {
            for (row, (_, ns)) in rows.iter_mut().zip(times) {
                row.push(ns);
            }
        }
        c.write_ns.push(r.diagnostics.finish_ns);
    }
    c
}

fn groups(functions: &Functions, strings: &mut Strings) -> GroupColumns {
    let mut c = GroupColumns::default();
    for (row, g) in functions.groups.iter().enumerate() {
        c.group.push(strings.id(&g.name));
        c.is_template.push(g.is_template);
        c.file.push(strings.opt(g.file.as_deref()));
        c.front_end_ns.push(g.front_end_ns);
        c.units.push(g.units as u32);
        c.several_ns.push(g.in_several_ns);
        for &(unit, ns) in &g.by_unit {
            c.by_unit.row.push(row as u32);
            c.by_unit.unit.push(unit);
            c.by_unit.ns.push(ns);
        }
    }
    c
}

fn optimized_functions(
    records: &[Invocation],
    functions: &Functions,
    strings: &mut Strings,
) -> FunctionColumns {
    let mut c = FunctionColumns::default();
    for (unit, (r, rows)) in records.iter().zip(&functions.rows).enumerate() {
        for (f, row) in r.functions.iter().zip(rows) {
            let Some(key) = row.key else { continue };
            c.unit.push(unit as u32);
            c.name.push(strings.id(&functions.names[row.name as usize]));
            c.key.push(strings.id(&functions.keys[key as usize]));
            c.group
                .push(strings.id(&functions.group_names[row.group as usize]));
            let file = row.file.map(|id| functions.files[id as usize].as_str());
            c.file.push(strings.opt(file));
            c.line.push(f.line);
            c.passes_ns.push(f.passes_ns);
            let main = f
                .pass_times
                .iter()
                .filter(|&&(p, _)| r.passes.get(p).is_some_and(|p| p.list == "rest"));
            c.main_ns.push(main.map(|&(_, ns)| ns).sum());
            c.body_ns.push(f.body.map_or(0, |b| b.self_ns));
        }
    }
    c
}

fn function_bodies(functions: &Functions, strings: &mut Strings) -> FunctionBodyColumns {
    let mut c = FunctionBodyColumns::default();
    for (key, bodies) in functions.keys.iter().zip(&functions.bodies) {
        let Some(bodies) = bodies else { continue };
        c.key.push(strings.id(key));
        c.ns.push(bodies.ns);
        c.units.push(bodies.units);
    }
    c
}

fn inline_functions(
    records: &[Invocation],
    functions: &Functions,
    strings: &mut Strings,
) -> Vec<Sid> {
    let mut inline: BTreeSet<Sid> = BTreeSet::new();
    for (r, rows) in records.iter().zip(&functions.rows) {
        for (f, row) in r.functions.iter().zip(rows) {
            if let Some(key) = row.key.filter(|_| f.declared_inline) {
                inline.insert(strings.id(&functions.keys[key as usize]));
            }
        }
    }
    inline.into_iter().collect()
}

fn body_tree(
    records: &[Invocation],
    functions: &Functions,
    limits: &Limits,
    strings: &mut Strings,
) -> BodyTrees {
    let limits = BodyLimits::new(limits);
    let mut tree = BodyTrees::default();
    let mut build = Bodies::default();
    // Files, groups and names as one range of numbers; only those that are
    // kept go into the report's strings.
    let tables = [&functions.files, &functions.group_names, &functions.names];
    let groups = functions.files.len() as Sid;
    let names = groups + functions.group_names.len() as Sid;
    let mut sid = |mut n: Sid| {
        for table in tables {
            match usize::try_from(n).ok().map(|n| table.get(n)) {
                None => break,
                Some(Some(s)) => return strings.id(s),
                Some(None) => n -= table.len() as Sid,
            }
        }
        -1
    };
    for (unit, (r, rows)) in records.iter().zip(&functions.rows).enumerate() {
        // In C++ everything is preprocessed before anything is parsed, so the
        // time in headers and in bodies adds up. In C they alternate: a body
        // in a header is part of the time in that header, so only those in
        // the source itself count here.
        let source = r.unit.main_input.as_deref();
        let in_headers = r.gcc.frontend.as_deref() == Some("cc1");
        let mut bodies = Bodies::default();
        for (f, row) in r.functions.iter().zip(rows) {
            if f.body.is_none() || (in_headers && f.file != source) {
                continue;
            }
            let file = row.file.map_or(-1, Sid::from);
            let (group, name) = (groups + Sid::from(row.group), names + Sid::from(row.name));
            bodies.add(&f, file, group, name);
        }
        tree.push_unit(unit as i64, &bodies, &limits, &mut sid);
        build.merge(&bodies);
    }
    tree.push_all(&build, &limits, &mut sid);
    tree
}

fn passes(
    records: &[Invocation],
    functions: &Functions,
    limits: &Limits,
    strings: &mut Strings,
) -> PassViews {
    let pass_limit = limits.get("function-passes");
    let function_limit = limits.get("pass-functions");
    let mut c = PassViews::default();
    let mut build = ByKey::new();
    for (unit, (r, rows)) in records.iter().zip(&functions.rows).enumerate() {
        let nodes = c.pass_tree.nodes_of(r, |s| strings.id(s));
        c.unit_passes.push(unit as u32, r, &nodes);
        let mut of_unit = ByKey::new();
        for (f, row) in r.functions.iter().zip(rows) {
            let Some(key) = row.key else { continue };
            let key = strings.id(&functions.keys[key as usize]);
            let times = || {
                f.pass_times
                    .iter()
                    .filter_map(|&(p, ns)| nodes.get(p).map(|&n| (n, ns)))
            };
            add_times(&mut of_unit, key, times());
            add_times(&mut build, key, times());
        }
        let (tree, unit) = (&c.pass_tree, unit as i64);
        push_all(&mut c.function_passes, tree, unit, &of_unit, pass_limit);
        c.pass_functions
            .push_all(tree, unit, &of_unit, function_limit);
    }
    c.pass_functions
        .push_all(&c.pass_tree, -1, &build, function_limit);
    c
}

fn includes(records: &[Invocation], summary: &Summary, strings: &mut Strings) -> IncludeColumns {
    let mut c = IncludeColumns::default();
    for (unit, r) in records.iter().enumerate() {
        let Some(inc) = &r.includes else { continue };
        let files: Vec<(Sid, bool)> = inc
            .files
            .iter()
            .map(|f| {
                let path = display_path(&r.process.cwd, &f.path, &summary.project_root);
                (strings.id(&path), in_project(&path))
            })
            .collect();
        for &(file, parent, ns) in &inc.nodes {
            let Some(&(sid, project)) = files.get(file) else {
                continue;
            };
            c.unit.push(unit as u32);
            c.file.push(sid);
            c.parent.push(parent);
            c.preprocess_ns.push(ns);
            c.project.push(project);
        }
    }
    c
}

fn project_graph(
    records: &[Invocation],
    summary: &Summary,
    strings: &mut Strings,
) -> ProjectGraphColumns {
    let mut graph = ProjectGraph::default();
    for (unit, r) in records.iter().enumerate() {
        let display = |path: &str| display_path(&r.process.cwd, path, &summary.project_root);
        graph.add(unit as u32, r, display, |path| strings.id(path));
    }
    graph.columns()
}

fn headers(headers: &[HeaderTotal], strings: &mut Strings) -> HeaderColumns {
    let mut c = HeaderColumns::default();
    for (row, h) in headers.iter().enumerate() {
        c.file.push(strings.id(&h.path));
        c.bytes.push(h.bytes);
        c.source.push(h.is_source);
        c.from_project.push(h.included_by_project);
        c.own_ns.push(h.own_ns);
        c.below_ns.push(h.below_ns);
        c.below_files.push(h.files_below as u32);
        for u in &h.by_unit {
            c.by_unit.row.push(row as u32);
            c.by_unit.unit.push(u.unit);
            c.by_unit.own_ns.push(u.own_ns);
            c.by_unit.below_ns.push(u.below_ns);
        }
    }
    c
}

fn timevars(records: &[Invocation], strings: &mut Strings) -> TimevarColumns {
    let mut c = TimevarColumns::default();
    for (unit, r) in records.iter().enumerate() {
        for t in r.listed_timevars() {
            c.unit.push(unit as u32);
            c.name.push(strings.id(&t.name));
            c.wall_ns.push(t.wall_ns);
        }
    }
    c
}
