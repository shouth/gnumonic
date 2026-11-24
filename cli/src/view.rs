// SPDX-License-Identifier: Apache-2.0
//
// The data embedded in the HTML report.
//
// The CLI does everything that depends on GCC's details or on all units at
// once: path normalization, phases, function identity and template keys,
// shares, unit labels. Those results become columns next to the raw rows.
// The page itself only groups and sums rows by these keys, sorts and filters,
// so that its numbers are defined exactly as in the text reports.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::body_tree::{Bodies, BodyLimits, BodyTrees};
use crate::causes::display_path;
use crate::functions::{group_key, identity, strip_clone_suffix};
use crate::include_cost::Measurement;
use crate::include_graph::{ProjectGraph, ProjectGraphColumns};
use crate::include_reach::{BuildReach, Reach, ReachColumns};
use crate::invocation::{BodyKind, Invocation, Phase};
use crate::limits::{Limit, Limits};
use crate::pass_tree::{
    ByKey, FunctionPasses, PassFunctions, PassTree, UnitPasses, add_times, push_all,
};
use crate::summary::{BuildStats, SessionExit, SessionInfo, Summary, UnmeasuredCompiler};

pub const VIEW_SCHEMA: &str = "gnumonic.view/1";

type Sid = i64;

#[derive(Serialize)]
pub struct View<'a> {
    schema: &'static str,
    strings: Vec<String>,
    build: BuildView<'a>,
    /// Phase names, in the order of `units.phases` rows.
    phases: Vec<&'static str>,
    units: UnitColumns,
    functions: FunctionColumns,
    /// GCC's pass pipeline, one node per pass instance (see pass_tree).
    pass_tree: PassTree,
    /// Each unit's passes on the tree: self time and runs of each node.
    unit_passes: UnitPasses,
    /// For each pass node, the functions with the most time in it, in each
    /// unit and over all units (unit -1), kept by the pass-functions limit.
    pass_functions: PassFunctions,
    /// The self time of each pass instance on each function (by identity
    /// key) in each unit, kept at every level by the function-passes limit.
    function_passes: FunctionPasses,
    /// The front end's time in function bodies; null when no unit has it.
    body_tree: Option<BodyTrees>,
    /// Of the functions and templates with optimization time.
    group_bodies: GroupBodyColumns,
    function_bodies: FunctionBodyColumns,
    /// Keys of optimized functions declared inline, also by being defined in
    /// a class or constexpr.
    inline_functions: Vec<Sid>,
    /// The limits the report was made with, by list (null: all).
    limits: Vec<(&'static str, Limit)>,
    passes: PassColumns,
    includes: IncludeColumns,
    /// The includes the project's files have.
    project_graph: ProjectGraphColumns,
    /// What is below each included file, along all #include directives.
    include_reach: ReachColumns,
    /// Size of included files, by display path.
    header_bytes: Vec<(Sid, u64)>,
    timevars: TimevarColumns,
    include_costs: &'a [Measurement],
}

#[derive(Serialize)]
struct BuildView<'a> {
    command: &'a [String],
    exit: &'a Option<SessionExit>,
    project_root: String,
    ccache: bool,
    timevar_units: usize,
    unmeasured: &'a [UnmeasuredCompiler],
    #[serde(flatten)]
    stats: &'a BuildStats,
}

/// One entry per unit, in record order; `unit` columns elsewhere index these.
#[derive(Serialize, Default)]
struct UnitColumns {
    source: Vec<Sid>,
    variant: Vec<Sid>,
    frontend: Vec<Sid>,
    /// Relative to the start of the build.
    start_ns: Vec<u64>,
    end_ns: Vec<u64>,
    cpu_ns: Vec<u64>,
    peak_rss_bytes: Vec<u64>,
    gc_ns: Vec<u64>,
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
    is_template: Vec<bool>,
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
/// over all units, also those not optimizing them. Bodies that are not
/// optimized have no linkage or mangled name, so they are matched by name,
/// file and line; functions that share those are not here.
#[derive(Serialize, Default)]
struct FunctionBodyColumns {
    key: Vec<Sid>,
    ns: Vec<u64>,
    units: Vec<u32>,
}

/// The front end's time in the bodies of a function's or template's
/// instances over all units, of every function or template, also one that no
/// unit optimizes.
#[derive(Serialize, Default)]
struct GroupBodyColumns {
    group: Vec<Sid>,
    is_template: Vec<bool>,
    file: Vec<Sid>,
    ns: Vec<u64>,
    bodies: Vec<u32>,
    /// Units with a body of it or optimizing it.
    units: Vec<u32>,
    /// The part of the front end's and optimization time in functions that
    /// several units process.
    several_ns: Vec<u64>,
    /// Of those that no unit optimizes: the time in each unit.
    by_unit: GroupUnitColumns,
}

#[derive(Serialize, Default)]
struct GroupUnitColumns {
    /// Row in GroupBodyColumns.
    row: Vec<u32>,
    unit: Vec<u32>,
    ns: Vec<u64>,
}

#[derive(Serialize, Default)]
struct PassColumns {
    unit: Vec<u32>,
    name: Vec<Sid>,
    kind: Vec<Sid>,
    count: Vec<u64>,
    self_ns: Vec<u64>,
}

#[derive(Serialize, Default)]
struct IncludeColumns {
    unit: Vec<u32>,
    file: Vec<Sid>,
    /// Parent node index within the unit, -1 for the main file.
    parent: Vec<i64>,
    preprocess_ns: Vec<u64>,
    /// Included by the unit's source or by a header of the project.
    from_project: Vec<bool>,
}

/// Top-level timevars and their children (parent = the parent's name).
#[derive(Serialize, Default)]
struct TimevarColumns {
    unit: Vec<u32>,
    name: Vec<Sid>,
    parent: Vec<Sid>,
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
}

pub fn build<'a>(
    session: &SessionInfo,
    records: &[Invocation],
    summary: &'a Summary,
    include_costs: &'a [Measurement],
    limits: &Limits,
) -> View<'a> {
    let pass_limit = limits.get("function-passes");
    let function_limit = limits.get("pass-functions");
    let body_limits = BodyLimits::new(limits);
    let root = summary.project_root.as_path();
    let mut strings = Strings::default();
    let origin = session.start_ns;

    let mut units = UnitColumns {
        phases: vec![Vec::new(); Phase::ALL.len()],
        gc_phases: vec![Vec::new(); Phase::ALL.len()],
        own_phases: vec![Vec::new(); Phase::ALL.len()],
        ..Default::default()
    };
    let mut by_index: Vec<Option<&crate::summary::UnitStats>> = vec![None; records.len()];
    for u in &summary.units {
        if let Some(slot) = by_index.get_mut(u.index) {
            *slot = Some(u);
        }
    }
    let mut option_index: HashMap<(String, Vec<Sid>), u32> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        let stats = by_index[i];
        let options: Vec<Sid> = crate::summary::compile_options(r, root)
            .iter()
            .map(|o| strings.id(o))
            .collect();
        let compiler = r.process.argv.first().cloned().unwrap_or_default();
        let set = *option_index
            .entry((compiler, options))
            .or_insert_with_key(|(_, options)| {
                units.option_sets.push(options.clone());
                units.option_sets.len() as u32 - 1
            });
        units.options.push(set);
        units
            .source
            .push(strings.id(stats.map_or("?", |s| s.source.as_str())));
        units.variant.push(
            stats
                .and_then(|s| s.variant.as_deref())
                .map_or(-1, |v| strings.id(v)),
        );
        units
            .frontend
            .push(strings.id(r.gcc.frontend.as_deref().unwrap_or("")));
        units.start_ns.push(r.time.start_ns.saturating_sub(origin));
        units.end_ns.push(r.time.end_ns.saturating_sub(origin));
        units.cpu_ns.push(r.time.user_ns + r.time.sys_ns);
        units.peak_rss_bytes.push(r.memory.peak_rss_bytes);
        units.gc_ns.push(r.gc.wall_ns);
        units.share_ns.push(stats.map_or(0, |s| s.attributed_ns));
        units.errors.push(r.status.errors);
        units
            .argv
            .push(r.process.argv.iter().map(|a| strings.id(a)).collect());
        for (p, (_, ns)) in r.phases().into_iter().enumerate() {
            units.phases[p].push(ns);
        }
        for (p, (_, ns)) in r.gc_by_phase().into_iter().enumerate() {
            units.gc_phases[p].push(ns);
        }
        for (p, (_, ns)) in r.own_by_phase().into_iter().enumerate() {
            units.own_phases[p].push(ns);
        }
        units.write_ns.push(r.diagnostics.finish_ns);
    }

    let mut functions = FunctionColumns::default();
    let mut pass_tree = PassTree::default();
    let mut function_passes = FunctionPasses::default();
    let mut build_by_key = ByKey::new();
    let mut unit_passes = UnitPasses::default();
    let mut pass_functions = PassFunctions::default();
    let mut body_tree = BodyTrees::default();
    let mut build_bodies = Bodies::default();
    // By name, file and line: time and units of the bodies, and the keys of
    // the functions optimized.
    type Place = (String, Option<String>, i64);
    let mut inline_functions: BTreeSet<Sid> = BTreeSet::new();
    let mut place_bodies: HashMap<Place, (u64, HashSet<u32>)> = HashMap::new();
    let mut place_keys: HashMap<Place, HashSet<Sid>> = HashMap::new();
    // The front end's time in each unit, of the groups that no unit optimizes.
    let never_optimized: HashSet<&str> = summary
        .functions
        .groups
        .iter()
        .filter(|g| g.passes_ns == 0)
        .map(|g| g.name.as_str())
        .collect();
    let mut group_units: HashMap<&str, HashMap<u32, u64>> = HashMap::new();
    // Names of all bodies; only those the report keeps go into its strings.
    let mut body_names = Strings::default();
    let mut passes = PassColumns::default();
    let mut includes = IncludeColumns::default();
    let mut build_reach = BuildReach::default();
    let mut project_graph = ProjectGraph::default();
    let mut header_bytes: HashMap<Sid, u64> = HashMap::new();
    let mut timevars = TimevarColumns::default();
    for (u, r) in records.iter().enumerate() {
        let unit = u as u32;
        let display = |path: &str| display_path(&r.process.cwd, path, root);

        let pass_nodes = pass_tree.nodes_of(r, |s| strings.id(s));
        unit_passes.push(unit, r, &pass_nodes);
        let mut unit_by_key = ByKey::new();
        for f in r.functions.iter().filter(|f| f.passes_ns > 0) {
            let file = f.file.map(display);
            let (group, is_template) = group_key(strip_clone_suffix(f.name));
            let key = strings.id(&identity(&f, file.as_deref()));
            let times = || {
                f.pass_times
                    .iter()
                    .filter_map(|&(p, ns)| pass_nodes.get(p).map(|&n| (n, ns)))
            };
            add_times(&mut unit_by_key, key, times());
            add_times(&mut build_by_key, key, times());
            functions.unit.push(unit);
            functions.name.push(strings.id(strip_clone_suffix(f.name)));
            functions.key.push(key);
            functions.group.push(strings.id(&group));
            functions.is_template.push(is_template);
            functions
                .file
                .push(file.as_deref().map_or(-1, |p| strings.id(p)));
            functions.line.push(f.line);
            functions.passes_ns.push(f.passes_ns);
            functions.main_ns.push(
                f.pass_times
                    .iter()
                    .filter(|&&(p, _)| r.passes.get(p).is_some_and(|p| p.list == "rest"))
                    .map(|&(_, ns)| ns)
                    .sum(),
            );
            functions.body_ns.push(f.body.map_or(0, |b| b.self_ns));
            if f.declared_inline {
                inline_functions.insert(key);
            }
            let name = strip_clone_suffix(f.name).to_owned();
            place_keys
                .entry((name, file.clone(), f.line))
                .or_default()
                .insert(key);
        }

        push_all(
            &mut function_passes,
            &pass_tree,
            unit as i64,
            &unit_by_key,
            pass_limit,
        );
        pass_functions.push_all(&pass_tree, unit as i64, &unit_by_key, function_limit);

        // In C++ everything is preprocessed before anything is parsed, so the
        // time in headers and in bodies adds up. In C they alternate: a body
        // in a header is part of the time in that header, so only those in
        // the source itself count here.
        let source = r.unit.main_input.as_deref();
        let in_headers = r.gcc.frontend.as_deref() == Some("cc1");
        let mut bodies = Bodies::default();
        for f in r.functions.iter().filter(|f| f.body.is_some()) {
            let (group, _) = group_key(strip_clone_suffix(f.name));
            if let Some(body) = f.body.filter(|b| b.kind != BodyKind::Template) {
                let file = f.file.map(display);
                if let Some(&name) = never_optimized.get(group.as_str()) {
                    *group_units
                        .entry(name)
                        .or_default()
                        .entry(unit)
                        .or_default() += body.self_ns;
                }
                let name = strip_clone_suffix(f.name).to_owned();
                let place = place_bodies.entry((name, file, f.line)).or_default();
                place.0 += body.self_ns;
                place.1.insert(unit);
            }
            if in_headers && f.file != source {
                continue;
            }
            let file = f.file.map(display).map_or(-1, |p| body_names.id(&p));
            bodies.add(&f, file, body_names.id(&group), body_names.id(f.name));
        }
        body_tree.push_unit(unit as i64, &bodies, &body_limits, &mut |n| {
            usize::try_from(n).map_or(-1, |n| strings.id(&body_names.table[n]))
        });
        build_bodies.merge(&bodies);

        // By name, as the reports list passes.
        for p in &r.passes_by_name() {
            passes.unit.push(unit);
            passes.name.push(strings.id(&p.name));
            passes.kind.push(strings.id(&p.kind));
            passes.count.push(p.count);
            passes.self_ns.push(p.self_ns);
        }

        if let Some(inc) = &r.includes {
            let paths: Vec<String> = inc.files.iter().map(|f| display(&f.path)).collect();
            let in_project: Vec<bool> = paths.iter().map(|p| !Path::new(p).is_absolute()).collect();
            for &(file, parent, ns) in &inc.nodes {
                let Some(path) = paths.get(file) else {
                    continue;
                };
                let from_project = parent < 0
                    || inc
                        .nodes
                        .get(parent as usize)
                        .is_some_and(|p| in_project.get(p.0).copied().unwrap_or(false));
                let sid = strings.id(path);
                if let Some(b) = inc.files[file].bytes {
                    header_bytes.insert(sid, b);
                }
                includes.unit.push(unit);
                includes.file.push(sid);
                includes.parent.push(parent);
                includes.preprocess_ns.push(ns);
                includes.from_project.push(from_project);
            }
        }

        let reach = Reach::new(r, display);
        project_graph.add(unit, r, display, |path| strings.id(path));
        if let Some(reach) = &reach {
            let main = r.unit.main_input.as_deref().map(display);
            build_reach.add(unit, reach, |path| {
                let pseudo = path.rsplit('/').next().is_some_and(|n| n.starts_with('<'));
                (!pseudo && main.as_deref() != Some(path)).then(|| strings.id(path))
            });
        }

        for t in r.timevars().unwrap_or_default() {
            let parent = strings.id(&t.name);
            timevars.unit.push(unit);
            timevars.name.push(parent);
            timevars.parent.push(-1);
            timevars.wall_ns.push(t.wall_ns);
            for c in &t.children {
                timevars.unit.push(unit);
                timevars.name.push(strings.id(&c.name));
                timevars.parent.push(parent);
                timevars.wall_ns.push(c.wall_ns);
            }
        }
    }
    let mut header_bytes: Vec<(Sid, u64)> = header_bytes.into_iter().collect();
    header_bytes.sort();

    body_tree.push_all(&build_bodies, &body_limits, &mut |n| {
        usize::try_from(n).map_or(-1, |n| strings.id(&body_names.table[n]))
    });

    let mut group_bodies = GroupBodyColumns::default();
    for g in &summary.functions.groups {
        let row = group_bodies.group.len() as u32;
        group_bodies.group.push(strings.id(&g.name));
        group_bodies.is_template.push(g.is_template);
        group_bodies.file.push(if g.file.is_empty() {
            -1
        } else {
            strings.id(&g.file)
        });
        group_bodies.ns.push(g.front_end_ns);
        group_bodies.bodies.push(g.bodies as u32);
        group_bodies.several_ns.push(g.in_several_ns);
        group_bodies.units.push(g.units as u32);
        let mut units: Vec<_> = group_units
            .remove(g.name.as_str())
            .into_iter()
            .flatten()
            .collect();
        units.sort_unstable();
        for (unit, ns) in units {
            group_bodies.by_unit.row.push(row);
            group_bodies.by_unit.unit.push(unit);
            group_bodies.by_unit.ns.push(ns);
        }
    }

    let mut function_bodies = FunctionBodyColumns::default();
    // A function with several places (an IPA clone's name, say) adds them up.
    let mut by_key: HashMap<Sid, (u64, HashSet<u32>)> = HashMap::new();
    let mut shared: HashSet<Sid> = HashSet::new();
    for (place, keys) in &place_keys {
        if keys.len() > 1 {
            shared.extend(keys);
        } else if let Some((ns, units)) = place_bodies.get(place) {
            let entry = by_key.entry(*keys.iter().next().unwrap()).or_default();
            entry.0 += ns;
            entry.1.extend(units);
        }
    }
    let mut by_key: Vec<_> = by_key.into_iter().collect();
    by_key.sort_by_key(|(key, _)| *key);
    for (key, (ns, units)) in by_key {
        if !shared.contains(&key) {
            function_bodies.key.push(key);
            function_bodies.ns.push(ns);
            function_bodies.units.push(units.len() as u32);
        }
    }

    View {
        schema: VIEW_SCHEMA,
        strings: strings.table,
        build: BuildView {
            command: &summary.command,
            exit: &summary.exit,
            project_root: root.display().to_string(),
            ccache: summary.ccache,
            timevar_units: summary.timevar_units,
            unmeasured: &summary.unmeasured_compilers,
            stats: &summary.build,
        },
        phases: Phase::ALL.iter().map(|p| p.name()).collect(),
        units,
        functions,
        pass_functions: {
            pass_functions.push_all(&pass_tree, -1, &build_by_key, function_limit);
            pass_functions
        },
        unit_passes,
        function_passes,
        pass_tree,
        body_tree: (!build_bodies.is_empty()).then_some(body_tree),
        group_bodies,
        function_bodies,
        inline_functions: inline_functions.into_iter().collect(),
        limits: limits.resolved(),
        passes,
        includes,
        project_graph: project_graph.columns(),
        include_reach: build_reach.columns(limits.get("header-files")),
        header_bytes,
        timevars,
        include_costs,
    }
}
