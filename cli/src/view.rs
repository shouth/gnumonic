// SPDX-License-Identifier: Apache-2.0
//
// The data embedded in the HTML report.
//
// The CLI does everything that depends on GCC's details or on all units at
// once: path normalization, phases, function identity and template keys,
// shares, unit labels. Those results become columns next to the raw rows.
// The page itself only groups and sums rows by these keys, sorts and filters,
// so that its numbers are defined exactly as in the text reports.
//
// It comes in parts, which the page reads one by one: a browser's string holds
// half a gigabyte, and the details of a unit are only needed on its pages and
// those of its functions.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;

use crate::body_tree::{self, Bodies, BodyLimits, BodyTrees};
use crate::copies::{Copies, State};
use crate::functions::Functions;
use crate::headers::HeaderTotal;
use crate::include_graph::{ProjectGraph, ProjectGraphColumns};
use crate::invocation::{Invocation, Phase, Timevar};
use crate::limits::{Limit, Limits};
use crate::pass_tree::{FunctionPasses, Largest, PassFunctions, PassTree, Times, UnitPasses};
use crate::records::in_parallel;
use crate::requests::{self, RequestColumns};
use crate::scope;
use crate::strings::{Sid, Strings};
use crate::summary::{LeftOut, Session, SessionExit, Summary, UnmeasuredCompiler};

pub const VIEW_SCHEMA: &str = "gnumonic.view/41";

/// The parts of the view.
pub struct View<'a> {
    main: Main<'a>,
    functions: FunctionPart,
    strings: Vec<String>,
    /// The parts put as they were made: units' and templates'.
    pub made: crate::parts::Parts,
    /// What functions request, in parts by their numbers.
    function_requests: Vec<requests::FunctionRequestChunk>,
    /// Of all units, the functions with the most time in each pass, by pass
    /// node; read when a pass's page shows them.
    pass_functions: Vec<PassFunctions>,
    /// The front end of all units, read when the overview shows it, and of
    /// each header with a page, read when it shows it.
    front_end: requests::UnitFrontEnd,
    header_trees: requests::HeaderTrees,
    /// The lines that request instances, read when their list shows them.
    request_lines: requests::RequestLines,
    /// What they request, in parts of requests::LINE_CHUNK.
    line_trees: Vec<requests::LineTrees>,
    /// What templates' instances request, in parts of
    /// requests::TEMPLATE_CHUNKS.
    template_requests: Vec<requests::TemplateRequestChunk>,
    /// What a text report lists of the same.
    pub facts: Facts,
}

/// The lists of a report, as a text report has them: the same as the HTML
/// report's, the largest first.
#[derive(Default)]
pub struct Facts {
    pub functions: Vec<FunctionFact>,
    pub templates: Vec<requests::TemplateFact>,
    pub headers: Vec<HeaderFact>,
}

/// A function that some unit optimizes.
pub struct FunctionFact {
    pub name: String,
    /// The front end's time in its body and optimization: measured.
    pub itself_ns: u64,
    pub units: u32,
    pub file: Option<String>,
}

/// A header the project includes.
pub struct HeaderFact {
    pub path: String,
    pub units: usize,
    /// The front end's time for it alone, without what it includes: reading
    /// and the rest, estimated so much of so many samples; not the instances
    /// its lines request. Then optimizing the functions defined in it, but
    /// instances.
    pub itself: crate::headers::Time,
    pub back_ns: u64,
    pub bytes: Option<u64>,
}

/// About the characters of a part of the strings.
const STRINGS_PART: usize = 32 << 20;

/// A part of the view: its name and what it is.
pub type Part<'a> = (String, Box<dyn erased::Json + Sync + 'a>);

mod erased {
    /// What can be written as JSON, whatever its type.
    pub trait Json {
        fn write(&self, out: &mut dyn std::io::Write) -> serde_json::Result<()>;
    }

    impl<T: serde::Serialize> Json for T {
        fn write(&self, out: &mut dyn std::io::Write) -> serde_json::Result<()> {
            serde_json::to_writer(out, self)
        }
    }
}

impl View<'_> {
    /// `main` has the number of parts that the strings are in; a unit's
    /// details are `unit-<index>`, those of a template `template-<row>`, what
    /// functions request `requests-<number % FUNCTION_CHUNKS>`.
    pub fn parts(&self) -> Vec<Part<'_>> {
        let mut parts: Vec<Part> = vec![
            ("main".to_owned(), Box::new(&self.main)),
            ("functions".to_owned(), Box::new(&self.functions)),
        ];
        for (i, strings) in string_parts(&self.strings).into_iter().enumerate() {
            parts.push((format!("strings-{i}"), Box::new(strings)));
        }
        for (c, chunk) in self.function_requests.iter().enumerate() {
            parts.push((format!("requests-{c}"), Box::new(chunk)));
        }
        for (n, functions) in self.pass_functions.iter().enumerate() {
            parts.push((format!("pass-functions-{n}"), Box::new(functions)));
        }
        parts.push(("front-end".to_owned(), Box::new(&self.front_end)));
        parts.push(("header-trees".to_owned(), Box::new(&self.header_trees)));
        parts.push(("request-lines".to_owned(), Box::new(&self.request_lines)));
        for (c, trees) in self.line_trees.iter().enumerate() {
            parts.push((format!("line-trees-{c}"), Box::new(trees)));
        }
        for (c, chunk) in self.template_requests.iter().enumerate() {
            parts.push((format!("template-requests-{c}"), Box::new(chunk)));
        }
        parts
    }
}

fn string_parts(strings: &[String]) -> Vec<&[String]> {
    let mut parts = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, s) in strings.iter().enumerate() {
        size += s.len();
        if size >= STRINGS_PART {
            parts.push(&strings[start..=i]);
            (start, size) = (i + 1, 0);
        }
    }
    parts.push(&strings[start..]);
    parts
}

#[derive(Serialize)]
struct Main<'a> {
    schema: &'static str,
    string_parts: usize,
    /// How many parts what the lines that request instances request is in
    /// ("line-trees-N").
    line_tree_parts: usize,
    build: BuildView<'a>,
    /// In the order of `units.phases` rows.
    phases: Vec<PhaseView>,
    units: UnitColumns,
    others: RunColumns,
    /// Every function and template.
    groups: GroupColumns,
    /// The front end's time in function bodies.
    body_tree: BodyTrees,
    #[serde(flatten)]
    passes: PassViews,
    includes: IncludeColumns,
    /// The includes the project's files have.
    project_graph: ProjectGraphColumns,
    headers: HeaderColumns,
    /// Files from outside of the project as `#include <...>` names them, by
    /// the name most includes have: shorter than their paths.
    spelled: SpelledColumns,
    /// Templates, with what they make the front end process.
    templates: RequestColumns,
    timevars: TimevarColumns,
    /// The files of the project the units read.
    sources: SourceColumns,
    /// The limits the report was made with, by list (null: all).
    limits: Vec<(&'static str, Limit)>,
}

/// The functions that some unit optimizes, by number (`key`).
#[derive(Serialize)]
struct FunctionPart {
    functions: FunctionColumns,
    /// Those that no unit optimizes, but whose bodies some unit processes.
    unoptimized: UnoptimizedColumns,
    function_bodies: FunctionBodyColumns,
    function_code: FunctionCodeColumns,
    function_inlinings: InliningColumns,
    /// Where the preprocessor found files (see file_groups): the groups, and
    /// of the files of functions, templates and headers, the group of each.
    file_groups: FileGroupColumns,
    /// Those declared inline, also by being defined in a class or constexpr.
    inline_functions: Vec<Sid>,
    /// The front end of all units, and of each header with a page, as that
    /// of a unit is: parts of their own.
    #[serde(skip)]
    front_ends: requests::FrontEnds,
    /// Of each function: what it requests first, in all.
    requested: requests::RequestedTotals,
}

/// What only the pages of a unit and of its functions show; its front end
/// is a part of its own (`unit-front-<unit>`), made later.
#[derive(Serialize)]
struct UnitDetails<'a> {
    /// The self time of each pass instance on each function, of as many as the
    /// unit-functions limit keeps, at every level by the function-passes limit.
    function_passes: FunctionPasses,
    /// For each pass node, the functions with the most time in it, kept by the
    /// pass-functions limit; none where `function_passes` has all of them,
    /// which the page makes it from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pass_functions: Option<PassFunctions>,
    /// The front end's time in function bodies, from kinds down; empty for a
    /// unit whose front end is told by files, which has them there.
    body_tree: &'a body_tree::Rows,
}

#[derive(Serialize)]
struct BuildView<'a> {
    command: &'a [String],
    exit: &'a Option<SessionExit>,
    project_root: String,
    ccache: bool,
    /// Units with timevars that gnumonic does not understand.
    unread_timevars: usize,
    /// What the report is of, when not of the whole build.
    scope: &'a Option<scope::Named>,
    /// Runs that are in here for the precompiled headers they make.
    precompiled: usize,
    /// Runs that are not in here: of sources not in the scope, and configure checks.
    others: LeftOut,
    checks: LeftOut,
    unmeasured: &'a [UnmeasuredCompiler],
    /// The versions of GCC that made the runs, the most runs first.
    compilers: &'a [crate::summary::Compiler],
    wall_ns: u64,
    cpus: usize,
    compiler_runs: usize,
    compiler_wall_ns: u64,
    compiler_cpu_ns: u64,
    compiler_busy_ns: u64,
    average_parallelism: f64,
    max_parallelism: usize,
    /// Runs that ended with errors, records that could not be read, and what
    /// else makes the measurements less than whole.
    failed_runs: usize,
    unreadable_records: usize,
    health: &'a crate::summary::Health,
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

/// Runs that the report is not of.
#[derive(Serialize, Default)]
struct RunColumns {
    source: Vec<Sid>,
    /// Relative to the start of the build.
    start_ns: Vec<u64>,
    end_ns: Vec<u64>,
}

/// Functions that no unit optimizes; their bodies are in FunctionBodyColumns.
#[derive(Serialize, Default)]
struct UnoptimizedColumns {
    key: Vec<Sid>,
    name: Vec<Sid>,
    group: Vec<Sid>,
    file: Vec<Sid>,
    line: Vec<i64>,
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
    /// The file whose code it is, as the front end has its body: of an
    /// instance, the one that requests it first.
    placed: Vec<Sid>,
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

/// Groups of files by where the preprocessor found them, and the group of
/// files.
#[derive(Serialize, Default)]
struct FileGroupColumns {
    name: Vec<Sid>,
    system: Vec<bool>,
    file: Vec<Sid>,
    group: Vec<u32>,
    /// The searched directory the file is in, as shown ("" beside the sources).
    under: Vec<Sid>,
}

/// What inlining left of functions in others, over all units: of the
/// instructions of `into`, those of `from` (the outermost function inlined
/// that an instruction is of), the copies, in how many units. Of each `into`,
/// the largest INLININGS, and those of a hundredth of its instructions or of
/// `from`'s inlined ones; the rest are what the totals do not tell.
#[derive(Serialize, Default)]
struct InliningColumns {
    into: Vec<Sid>,
    from: Vec<Sid>,
    copies: Vec<u64>,
    insns: Vec<u64>,
    units: Vec<u32>,
}

/// What functions were compiled to over all units: their instructions, in
/// how many units; the copies of their bodies that inlining left in others,
/// those copies' instructions, in how many units. Of those with any.
#[derive(Serialize, Default)]
struct FunctionCodeColumns {
    key: Vec<Sid>,
    insns: Vec<u64>,
    units: Vec<u32>,
    /// Of those instructions, those of functions inlined into it.
    of_inlined: Vec<u64>,
    inlined_copies: Vec<u64>,
    inlined_insns: Vec<u64>,
    inlined_units: Vec<u32>,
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
    /// For each pass node, the functions with the most time in it over all
    /// units, kept by the pass-functions limit: a part of its own each.
    #[serde(skip)]
    pass_functions: Vec<PassFunctions>,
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
    /// The front end's time for the file but reading it (its functions'
    /// bodies, what it declares; not the instances its lines request), summed over
    /// units;
    /// the part of it estimated from samples, and how many those are.
    front_own_ns: Vec<u64>,
    front_own_estimated_ns: Vec<u64>,
    front_own_samples: Vec<u64>,
    /// The same with the files below it.
    front_below_ns: Vec<u64>,
    front_below_estimated_ns: Vec<u64>,
    front_below_samples: Vec<u64>,
    /// Optimizing the functions defined in it, but instances, summed over
    /// units; and with the files below it.
    back_own_ns: Vec<u64>,
    back_below_ns: Vec<u64>,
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
    /// The front end's time for the file but reading it, and with the files
    /// below it.
    front_own_ns: Vec<u64>,
    front_below_ns: Vec<u64>,
    back_own_ns: Vec<u64>,
    back_below_ns: Vec<u64>,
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

/// The files that the units read (those of the project, or all), and whether
/// what is in them is in the report: then in the part `source-<row>`.
#[derive(Serialize, Default)]
struct SourceColumns {
    file: Vec<Sid>,
    /// Why what is in it is not in the report: "changed" while the build read
    /// it, "not kept" by the session, "left out" of the report; "" when it is.
    kept: Vec<&'static str>,
}

/// What a file of the project has in it, as the build read it, and what of
/// its lines the records tell but its front end's tree.
#[derive(Serialize, Default)]
struct SourcePart {
    text: String,
    /// The bodies of the functions in it: first and last lines, each once.
    bodies: Vec<(i64, i64)>,
    includes: IncludeLines,
    /// The #include directives of other files that name it, as `includes`
    /// has them but with the file they are in (in the report's strings).
    included_from: IncludeLines,
    requested: RequestedLines,
}

/// The functions that are instances its lines request first, in each unit
/// (the unit, the line, the function's number in the report), and what each
/// takes there: the front end in its body, and optimizing it.
#[derive(Serialize, Default)]
struct RequestedLines {
    line: Vec<i64>,
    unit: Vec<u32>,
    key: Vec<Sid>,
    body_ns: Vec<u64>,
    back_ns: Vec<u64>,
}

/// The #include directives of a file: the line, the file it names (in the
/// report's strings; -1 when not known), the units whose compilers read that
/// file there, and those where it read nothing, the file being read before
/// (under an include guard or #pragma once).
#[derive(Serialize, Default)]
struct IncludeLines {
    line: Vec<i64>,
    file: Vec<Sid>,
    read: Vec<Vec<u32>>,
    skipped: Vec<Vec<u32>>,
}

/// The files that the units read, those of the project or all (`which`);
/// with each that is in the report, its path to read it by, its row, and what
/// its lines are told of.
fn source_files(
    records: &[Invocation],
    summary: &Summary,
    by_file: &[requests::UnitFiles],
    copies: &Copies,
    which: SourceFiles,
    strings: &mut Strings,
) -> (SourceColumns, Vec<(std::path::PathBuf, usize, SourcePart)>) {
    let with_text = which != SourceFiles::None;
    let project = &summary.project;
    let functions = &summary.functions;
    let mut files = BTreeSet::new();
    for r in records {
        let included = r
            .includes
            .iter()
            .flat_map(|inc| &inc.files)
            .map(|f| f.path.as_str());
        for path in included.chain(r.unit.main_input.as_deref()) {
            if !path.is_empty() && !crate::paths::is_pseudo_file(path) {
                files.insert(project.display(&r.process.cwd, path));
            }
        }
    }
    let mut c = SourceColumns::default();
    let mut read: HashMap<String, (std::path::PathBuf, usize)> = HashMap::new();
    for file in files
        .into_iter()
        .filter(|f| which == SourceFiles::All || project.contains(f))
    {
        let path = project.root().join(&file);
        let kept = match copies.of(&path) {
            Some(State::Copy(_)) if with_text => {
                read.insert(file.clone(), (path, c.file.len()));
                ""
            }
            Some(State::Copy(_)) => "left out",
            Some(State::Changed) => "changed",
            Some(State::Unreadable) | None => "not kept",
        };
        c.file.push(strings.id(&file));
        c.kept.push(kept);
    }
    // What the records tell of their lines.
    let mut bodies: HashMap<&str, BTreeSet<(i64, i64)>> = HashMap::new();
    // By (line, file it names): the units that read it there, and those where it read nothing.
    type Reads = BTreeMap<(i64, Sid), (Vec<u32>, Vec<u32>)>;
    let mut includes: HashMap<String, Reads> = HashMap::new();
    // By file named: (line, file it is in), as `includes`.
    let mut included_from: HashMap<String, Reads> = HashMap::new();
    let mut requested: HashMap<&str, RequestedLines> = HashMap::new();
    for (unit, r) in records.iter().enumerate() {
        let of = &by_file[unit];
        let functions_of = r.functions.iter().zip(&functions.rows[unit]).enumerate();
        for (i, (f, row)) in functions_of {
            let (Some(Some(file)), Some(Some(line)), Some(key)) =
                (of.placed.get(i), of.placed_line.get(i), row.key)
            else {
                continue;
            };
            if !read.contains_key(file.as_str()) {
                continue;
            }
            let lines = requested.entry(file.as_str()).or_default();
            lines.line.push(*line);
            lines.unit.push(unit as u32);
            lines.key.push(key.into());
            lines.body_ns.push(f.body.map_or(0, |b| b.self_ns));
            lines.back_ns.push(f.passes_ns);
        }
        for (f, row) in r.functions.iter().zip(&functions.rows[unit]) {
            let (Some(body), Some(file)) = (f.body, row.file) else {
                continue;
            };
            let file = functions.files[file as usize].as_str();
            if body.end_line >= f.line && read.contains_key(file) {
                bodies
                    .entry(file)
                    .or_default()
                    .insert((f.line, body.end_line));
            }
        }
        for edge in crate::include_graph::edges(r) {
            let from = project.display("", &edge.from.to_string_lossy());
            let to = edge.to.map(|to| project.display("", &to.to_string_lossy()));
            let add = |units: &mut (Vec<u32>, Vec<u32>)| {
                let units = if edge.read {
                    &mut units.0
                } else {
                    &mut units.1
                };
                if units.last() != Some(&(unit as u32)) {
                    units.push(unit as u32);
                }
            };
            // Of the file it names, where that is in the report.
            if let Some(to) = to.as_ref().filter(|to| read.contains_key(*to)) {
                let from = strings.id(&from);
                add(included_from
                    .entry(to.clone())
                    .or_default()
                    .entry((edge.line, from))
                    .or_default());
            }
            if !read.contains_key(&from) {
                continue;
            }
            let to = to.map_or(-1, |to| strings.id(&to));
            add(includes
                .entry(from)
                .or_default()
                .entry((edge.line, to))
                .or_default());
        }
    }
    let mut parts = Vec::with_capacity(read.len());
    for (file, (path, row)) in read {
        let mut part = SourcePart {
            bodies: bodies
                .remove(file.as_str())
                .unwrap_or_default()
                .into_iter()
                .collect(),
            requested: requested.remove(file.as_str()).unwrap_or_default(),
            ..SourcePart::default()
        };
        for ((line, to), (read, skipped)) in includes.remove(&file).unwrap_or_default() {
            let lines = &mut part.includes;
            lines.line.push(line);
            lines.file.push(to);
            lines.read.push(read);
            lines.skipped.push(skipped);
        }
        for ((line, from), (read, skipped)) in included_from.remove(&file).unwrap_or_default() {
            let lines = &mut part.included_from;
            lines.line.push(line);
            lines.file.push(from);
            lines.read.push(read);
            lines.skipped.push(skipped);
        }
        parts.push((path, row, part));
    }
    (c, parts)
}

/// The timevars the reports list.
#[derive(Serialize, Default)]
struct TimevarColumns {
    unit: Vec<u32>,
    name: Vec<Sid>,
    wall_ns: Vec<u64>,
    /// What GCC allocated in its collected heap under it.
    ggc_bytes: Vec<u64>,
}

/// What a text report lists: the same as the HTML report, without what only
/// that shows (trees, pages).
pub fn facts(session: &Session, summary: &Summary, limits: &Limits) -> Facts {
    let records = session.records.as_slice();
    let functions = &summary.functions;
    let requests = requests::analyze(records, functions, &summary.project);
    let mut sources = requests::Sources::new(summary.project.root(), &session.copies, None);
    let mut strings = Strings::default();
    let (by_file, _, _) = requests.unit_front_ends(
        records,
        functions,
        limits,
        requests::Files {
            project: &summary.project,
            pages: &HashSet::new(),
            trees: false,
        },
        &mut sources,
        &mut strings,
        &mut |_, _| {},
    );
    let header_fronts =
        crate::headers::front_ends(records, &summary.project, &summary.headers, &by_file);
    let optimized = optimized_functions(records, functions, &by_file, &mut strings);
    let unoptimized = unoptimized_functions(records, functions, &optimized, &mut strings);
    Facts {
        functions: function_facts(&optimized, &unoptimized, functions, &strings.table),
        templates: template_facts(requests.template_facts(limits), functions),
        headers: header_facts(&summary.headers, &header_fronts),
    }
}

/// Which files a report has what is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum SourceFiles {
    /// None: the report tells no line's text either.
    None,
    /// Those of the project.
    Project,
    /// Also those from outside of it, like the system's headers. Mind their
    /// licenses before passing the report on.
    All,
}

/// The view of a report; `files` those it has what is written in.
pub fn build<'a>(
    session: &Session,
    summary: &'a Summary,
    limits: &Limits,
    files: SourceFiles,
) -> View<'a> {
    let with_sources = files != SourceFiles::None;
    let records = session.records.as_slice();
    let mut strings = Strings::default();
    let functions = &summary.functions;
    let b = &summary.build;
    crate::progress::stage("function bodies and passes", 0);
    // The largest parts are put as soon as they are made.
    let made = crate::parts::Parts::default();
    let (body_tree, unit_bodies) = body_trees(records, functions, limits, &mut strings);
    let passes = passes(
        records,
        functions,
        limits,
        &mut strings,
        &unit_bodies,
        &made,
    );
    drop(unit_bodies);
    crate::progress::stage("templates", 0);
    let requests = requests::analyze(records, functions, &summary.project);
    // What is written on lines, as long as the files are as the build had them.
    let since = std::time::UNIX_EPOCH + std::time::Duration::from_secs(session.info.started_at);
    let mut sources = requests::Sources::new(summary.project.root(), &session.copies, Some(since));
    if !with_sources {
        sources = sources.untold();
    }
    let templates = requests.columns(limits, &mut sources, &mut strings, &mut |row, details| {
        made.put(format!("template-{row}"), &details);
    });
    crate::progress::stage("front ends", 0);
    // Every header has a page.
    let pages: std::collections::HashSet<&str> = summary
        .headers
        .iter()
        .filter(|h| !h.is_source)
        .map(|h| h.path.as_str())
        .collect();
    let (by_file, all_front_ends, function_requests) = requests.unit_front_ends(
        records,
        functions,
        limits,
        requests::Files {
            project: &summary.project,
            pages: &pages,
            trees: true,
        },
        &mut sources,
        &mut strings,
        &mut |record, front| made.put(format!("unit-front-{record}"), &front),
    );
    let header_fronts =
        crate::headers::front_ends(records, &summary.project, &summary.headers, &by_file);
    let mut main = Main {
        schema: VIEW_SCHEMA,
        build: BuildView {
            command: &summary.command,
            exit: &summary.exit,
            project_root: summary.project.root().display().to_string(),
            ccache: summary.ccache,
            unread_timevars: summary.unread_timevars,
            scope: &summary.scope,
            precompiled: summary.precompiled,
            others: summary.others,
            checks: summary.checks,
            unmeasured: &summary.unmeasured_compilers,
            compilers: &summary.compilers,
            wall_ns: b.wall_ns,
            cpus: b.cpus,
            compiler_runs: b.compiler_runs,
            compiler_wall_ns: b.compiler_wall_ns,
            compiler_cpu_ns: b.compiler_cpu_ns,
            compiler_busy_ns: b.compiler_busy_ns,
            average_parallelism: b.average_parallelism,
            max_parallelism: b.max_parallelism,
            failed_runs: b.failed_runs,
            unreadable_records: summary.unreadable_records.len(),
            health: &summary.health,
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
        units: units(session, summary, &mut strings),
        others: other_runs(session, summary, &mut strings),
        string_parts: 0,
        line_tree_parts: 0,
        groups: groups(functions, &mut strings),
        body_tree,
        passes,
        includes: includes(records, summary, &mut strings),
        project_graph: project_graph(records, summary, &mut strings),
        headers: headers(&summary.headers, &header_fronts, &mut strings),
        spelled: spelled(records, summary, &mut strings),
        templates,
        timevars: timevars(records, &mut strings),
        sources: SourceColumns::default(),
        limits: limits.resolved(),
    };
    let (source_columns, source_texts) = source_files(
        records,
        summary,
        &by_file,
        &session.copies,
        files,
        &mut strings,
    );
    main.sources = source_columns;
    let optimized = optimized_functions(records, functions, &by_file, &mut strings);
    let unoptimized = unoptimized_functions(records, functions, &optimized, &mut strings);
    let keys: HashSet<Sid> = optimized
        .key
        .iter()
        .chain(&unoptimized.key)
        .copied()
        .collect();
    let (function_requests, requested) = {
        crate::progress::stage("functions", 0);
        requests.function_requests(function_requests, &keys, limits, &mut sources, &mut strings)
    };
    let facts = Facts {
        functions: function_facts(&optimized, &unoptimized, functions, &strings.table),
        templates: template_facts(requests.template_facts(limits), functions),
        headers: header_facts(&summary.headers, &header_fronts),
    };
    let file_groups = {
        let groups = crate::file_groups::analyze(records, &summary.project);
        let files: BTreeSet<Sid> = optimized
            .file
            .iter()
            .chain(&unoptimized.file)
            .chain(main.templates.files())
            .chain(&main.headers.file)
            .copied()
            .filter(|&f| f >= 0)
            .collect();
        let mut c = FileGroupColumns {
            name: groups.names.iter().map(|n| strings.id(n)).collect(),
            system: groups.system.clone(),
            ..Default::default()
        };
        for f in files {
            if let Some((g, under)) = groups.of_file.get(&strings.table[f as usize]).cloned() {
                c.file.push(f);
                c.group.push(g);
                c.under.push(strings.id(&under));
            }
        }
        c
    };
    let mut functions = FunctionPart {
        file_groups,
        functions: optimized,
        unoptimized,
        function_bodies: function_bodies(functions),
        function_code: function_code(functions),
        function_inlinings: function_inlinings(functions),
        inline_functions: inline_functions(records, functions),
        front_ends: all_front_ends,
        requested,
    };
    let texts = in_parallel(&source_texts, |(path, _, _)| session.copies.text(path));
    for ((_, row, mut part), text) in source_texts.into_iter().zip(texts) {
        if let Some(text) = text {
            part.text = text;
            made.put(format!("source-{row}"), &part);
        }
    }
    main.string_parts = string_parts(&strings.table).len();
    let pass_functions = std::mem::take(&mut main.passes.pass_functions);
    let header_trees = functions.front_ends.take_files();
    let front_end = std::mem::take(&mut functions.front_ends.all);
    let request_lines = std::mem::take(&mut functions.front_ends.lines);
    let line_trees = std::mem::take(&mut functions.front_ends.line_trees);
    main.line_tree_parts = line_trees.len();
    let template_requests = std::mem::take(&mut functions.front_ends.template_requests);
    View {
        main,
        request_lines,
        line_trees,
        template_requests,
        pass_functions,
        front_end,
        header_trees,
        functions,
        strings: strings.table,
        function_requests,
        facts,
        made,
    }
}

fn units(session: &Session, summary: &Summary, strings: &mut Strings) -> UnitColumns {
    let records = &session.records;
    let start_ns = session.info.start_ns;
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
        let options: Vec<Sid> = crate::summary::compile_options(r, &summary.project)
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
        c.start_ns.push(r.time.start_ns.saturating_sub(start_ns));
        c.end_ns.push(r.time.end_ns.saturating_sub(start_ns));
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

fn other_runs(session: &Session, summary: &Summary, strings: &mut Strings) -> RunColumns {
    let mut c = RunColumns::default();
    let start_ns = session.info.start_ns;
    for run in &session.others {
        let source = run.source.as_ref().map(|s| s.display().to_string());
        let shown = source.map(|s| summary.project.display("/", &s));
        c.source.push(strings.opt(shown.as_deref()));
        c.start_ns.push(run.time.start_ns.saturating_sub(start_ns));
        c.end_ns.push(run.time.end_ns.saturating_sub(start_ns));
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
    by_file: &[requests::UnitFiles],
    strings: &mut Strings,
) -> FunctionColumns {
    let mut c = FunctionColumns::default();
    for (unit, (r, rows)) in records.iter().zip(&functions.rows).enumerate() {
        let placed = &by_file[unit].placed;
        for (i, (f, row)) in r.functions.iter().zip(rows).enumerate() {
            let Some(key) = row.key.filter(|_| f.passes_ns > 0) else {
                continue;
            };
            c.unit.push(unit as u32);
            c.name.push(strings.id(&functions.names[row.name as usize]));
            c.key.push(key.into());
            c.group
                .push(strings.id(&functions.group_names[row.group as usize]));
            let file = row.file.map(|id| functions.files[id as usize].as_str());
            c.file.push(strings.opt(file));
            c.line.push(f.line);
            c.passes_ns.push(f.passes_ns);
            // Where the front end is not told by files (C): where it is defined.
            let at = match placed.is_empty() {
                true => file,
                false => placed.get(i).and_then(Option::as_deref),
            };
            c.placed.push(strings.opt(at));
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

/// The functions that no unit optimizes, but whose bodies some unit
/// processes: one row each.
fn unoptimized_functions(
    records: &[Invocation],
    functions: &Functions,
    optimized: &FunctionColumns,
    strings: &mut Strings,
) -> UnoptimizedColumns {
    let known: HashSet<Sid> = optimized.key.iter().copied().collect();
    let mut seen: HashSet<Sid> = HashSet::new();
    let mut c = UnoptimizedColumns::default();
    for (r, rows) in records.iter().zip(&functions.rows) {
        for (f, row) in r.functions.iter().zip(rows) {
            let Some(key) = row.key.map(Sid::from) else {
                continue;
            };
            if known.contains(&key) || !seen.insert(key) {
                continue;
            }
            c.key.push(key);
            c.name.push(strings.id(&functions.names[row.name as usize]));
            c.group
                .push(strings.id(&functions.group_names[row.group as usize]));
            let file = row.file.map(|id| functions.files[id as usize].as_str());
            c.file.push(strings.opt(file));
            c.line.push(f.line);
        }
    }
    c
}

fn function_bodies(functions: &Functions) -> FunctionBodyColumns {
    let mut c = FunctionBodyColumns::default();
    for (key, bodies) in functions.bodies.iter().enumerate() {
        let Some(bodies) = bodies else { continue };
        c.key.push(key as Sid);
        c.ns.push(bodies.ns);
        c.units.push(bodies.units);
    }
    c
}

fn function_code(functions: &Functions) -> FunctionCodeColumns {
    let mut c = FunctionCodeColumns::default();
    for (key, code) in functions.code.iter().enumerate() {
        if code.insns == 0 && code.inlined_copies == 0 {
            continue;
        }
        c.key.push(key as Sid);
        c.insns.push(code.insns);
        c.units.push(code.units);
        c.of_inlined.push(code.of_inlined);
        c.inlined_copies.push(code.inlined_copies);
        c.inlined_insns.push(code.inlined_insns);
        c.inlined_units.push(code.inlined_units);
    }
    c
}

/// Inlinings kept of each function inlined into, whatever their size.
const INLININGS: usize = 10;

fn function_inlinings(functions: &Functions) -> InliningColumns {
    let mut c = InliningColumns::default();
    let mut rank = 0;
    let mut last = None;
    // By `into`, the largest first.
    for i in &functions.inlinings {
        if last != Some(i.into) {
            (last, rank) = (Some(i.into), 0);
        }
        rank += 1;
        let [into, from] = [i.into, i.from].map(|k| functions.code[k as usize]);
        if rank > INLININGS && i.insns * 100 < into.insns && i.insns * 100 < from.inlined_insns {
            continue;
        }
        c.into.push(i.into as Sid);
        c.from.push(i.from as Sid);
        c.copies.push(i.copies);
        c.insns.push(i.insns);
        c.units.push(i.units);
    }
    c
}

fn inline_functions(records: &[Invocation], functions: &Functions) -> Vec<Sid> {
    let mut inline: BTreeSet<Sid> = BTreeSet::new();
    for (r, rows) in records.iter().zip(&functions.rows) {
        for (f, row) in r.functions.iter().zip(rows) {
            if let Some(key) = row.key.filter(|_| f.declared_inline) {
                inline.insert(key.into());
            }
        }
    }
    inline.into_iter().collect()
}

/// The tree of all units, and each unit's.
fn body_trees(
    records: &[Invocation],
    functions: &Functions,
    limits: &Limits,
    strings: &mut Strings,
) -> (BodyTrees, Vec<body_tree::Rows>) {
    let limits = BodyLimits::new(limits);
    let mut units = Vec::with_capacity(records.len());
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
    for (r, rows) in records.iter().zip(&functions.rows) {
        // A unit with requests has its front end by files, its bodies among them.
        let told_by_files = r.requests.is_some();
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
            let (group, name) = (groups + Sid::from(row.group), names + Sid::from(row.name));
            bodies.add(&f, group, name);
        }
        units.push(match told_by_files {
            true => body_tree::Rows::default(),
            false => body_tree::of_unit(&bodies, &limits, &mut sid),
        });
        build.merge(&bodies);
    }
    (body_tree::of_all(&build, &limits, &mut sid), units)
}

/// The passes over all units, and those on the functions of each unit.
/// The passes over all units; each unit's, with its function bodies, put as
/// the part `unit-<unit>`.
fn passes(
    records: &[Invocation],
    functions: &Functions,
    limits: &Limits,
    strings: &mut Strings,
    bodies: &[body_tree::Rows],
    made: &crate::parts::Parts,
) -> PassViews {
    let pass_limit = limits.get("function-passes");
    let function_limit = limits.get("pass-functions");
    let unit_limit = limits.get("unit-functions");
    // Where a unit's passes on functions are all there, the page makes its
    // functions by pass from them.
    let whole = pass_limit == Limit::All && unit_limit == Limit::All;
    let mut c = PassViews::default();
    let mut nodes = Vec::with_capacity(records.len());
    for (unit, r) in records.iter().enumerate() {
        nodes.push(c.pass_tree.nodes_of(r, |s| strings.id(s)));
        c.unit_passes.push(unit as u32, r, &nodes[unit]);
    }
    let tree = &c.pass_tree;
    let times_of = |unit: u32, f: usize| {
        let nodes = &nodes[unit as usize];
        let times = &records[unit as usize].functions.passes[f];
        times
            .iter()
            .filter_map(|&(p, ns)| nodes.get(p).map(|&n| (n, ns)))
    };

    let units: Vec<u32> = (0..records.len() as u32).collect();
    in_parallel(&units, |&unit| {
        // Clones of a function add up.
        let mut by_key: BTreeMap<u32, (u64, Vec<usize>)> = BTreeMap::new();
        let list = &records[unit as usize].functions.list;
        for (f, row) in functions.rows[unit as usize].iter().enumerate() {
            let Some(key) = row.key else { continue };
            let (ns, of_key) = by_key.entry(key).or_default();
            *ns += list[f].passes_ns;
            of_key.push(f);
        }
        let mut largest: Vec<(u32, u64)> = by_key.iter().map(|(&key, e)| (key, e.0)).collect();
        largest.sort_by_key(|&(key, ns)| (std::cmp::Reverse(ns), key));
        largest.truncate(unit_limit.keep(largest.len()));
        let kept: HashSet<u32> = largest.into_iter().map(|(key, _)| key).collect();

        let mut passes = FunctionPasses::default();
        let mut functions = Largest::new(tree, function_limit);
        let mut times = Times::new(tree);
        for (key, (_, of_key)) in by_key {
            for f in of_key {
                times.add(times_of(unit, f));
            }
            functions.add(key.into(), &times);
            if kept.contains(&key) {
                passes.push(key.into(), &times, pass_limit);
            }
            times.clear();
        }
        let details = UnitDetails {
            function_passes: passes,
            pass_functions: (!whole).then(|| functions.finish()),
            body_tree: &bodies[unit as usize],
        };
        made.put(format!("unit-{unit}"), &details);
    });

    // Over all units: each function's rows, some functions at a time.
    let mut by_key: Vec<Vec<(u32, u32)>> = vec![Vec::new(); functions.keys.len()];
    for (unit, rows) in functions.rows.iter().enumerate() {
        for (f, row) in rows.iter().enumerate() {
            if let Some(key) = row.key {
                by_key[key as usize].push((unit as u32, f as u32));
            }
        }
    }
    const AT_A_TIME: usize = 20_000;
    let chunks: Vec<_> = by_key.chunks(AT_A_TIME).enumerate().collect();
    let parts = in_parallel(&chunks, |&(chunk, keys)| {
        let mut functions = Largest::new(tree, function_limit);
        let mut times = Times::new(tree);
        for (i, rows) in keys.iter().enumerate() {
            for &(unit, f) in rows {
                times.add(times_of(unit, f as usize));
            }
            functions.add((chunk * AT_A_TIME + i) as Sid, &times);
            times.clear();
        }
        functions
    });
    let mut all = Largest::new(tree, function_limit);
    parts.into_iter().for_each(|part| all.merge(part));
    c.pass_functions = all.finish_by_node();
    c
}

#[derive(Serialize, Default)]
struct SpelledColumns {
    file: Vec<Sid>,
    name: Vec<Sid>,
}

fn spelled(records: &[Invocation], summary: &Summary, strings: &mut Strings) -> SpelledColumns {
    let mut names: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for r in records {
        let Some(inc) = &r.includes else { continue };
        for (d, &file) in inc.directives.iter().zip(&inc.directive_files) {
            let Some(f) = usize::try_from(file).ok().and_then(|f| inc.files.get(f)) else {
                continue;
            };
            if d.3 != 1 {
                continue;
            }
            let path = summary.project.display(&r.process.cwd, &f.path);
            if summary.project.contains(&path) {
                continue;
            }
            *names
                .entry(path)
                .or_default()
                .entry(format!("<{}>", d.2))
                .or_default() += 1;
        }
    }
    let mut c = SpelledColumns::default();
    for (path, of) in names {
        // The most usual, then the shortest.
        let Some((name, _)) = of
            .iter()
            .max_by_key(|(n, k)| (**k, std::cmp::Reverse(n.len())))
        else {
            continue;
        };
        c.file.push(strings.id(&path));
        c.name.push(strings.id(name));
    }
    c
}

fn includes(records: &[Invocation], summary: &Summary, strings: &mut Strings) -> IncludeColumns {
    let mut c = IncludeColumns::default();
    for (unit, r) in records.iter().enumerate() {
        let Some(inc) = &r.includes else { continue };
        let mut files: Vec<Option<(Sid, bool)>> = vec![None; inc.files.len()];
        for &(file, parent, ns) in &inc.nodes {
            let Some(f) = inc.files.get(file) else {
                continue;
            };
            let (sid, project) = *files[file].get_or_insert_with(|| {
                let path = summary.project.display(&r.process.cwd, &f.path);
                (strings.id(&path), summary.project.contains(&path))
            });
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
        graph.add(unit as u32, r, &summary.project, |path| strings.id(path));
    }
    graph.columns()
}

fn headers(
    headers: &[HeaderTotal],
    fronts: &[Vec<crate::headers::HeaderFront>],
    strings: &mut Strings,
) -> HeaderColumns {
    let mut c = HeaderColumns::default();
    for ((row, h), fronts) in headers.iter().enumerate().zip(fronts) {
        let mut own = crate::headers::Time::default();
        let mut below = crate::headers::Time::default();
        let (mut back_own, mut back_below) = (0, 0);
        for f in fronts {
            own.add(f.own);
            below.add(f.below);
            back_own += f.back_own;
            back_below += f.back_below;
        }
        c.back_own_ns.push(back_own);
        c.back_below_ns.push(back_below);
        c.front_own_ns.push(own.ns);
        c.front_own_estimated_ns.push(own.estimated_ns);
        c.front_own_samples.push(own.samples);
        c.front_below_ns.push(below.ns);
        c.front_below_estimated_ns.push(below.estimated_ns);
        c.front_below_samples.push(below.samples);
        c.file.push(strings.id(&h.path));
        c.bytes.push(h.bytes);
        c.source.push(h.is_source);
        c.from_project.push(h.included_by_project);
        c.own_ns.push(h.own_ns);
        c.below_ns.push(h.below_ns);
        c.below_files.push(h.files_below as u32);
        for (u, f) in h.by_unit.iter().zip(fronts) {
            c.by_unit.row.push(row as u32);
            c.by_unit.unit.push(u.unit);
            c.by_unit.own_ns.push(u.own_ns);
            c.by_unit.below_ns.push(u.below_ns);
            c.by_unit.front_own_ns.push(f.own.ns);
            c.by_unit.front_below_ns.push(f.below.ns);
            c.by_unit.back_own_ns.push(f.back_own);
            c.by_unit.back_below_ns.push(f.back_below);
        }
    }
    c
}

fn timevars(records: &[Invocation], strings: &mut Strings) -> TimevarColumns {
    let mut c = TimevarColumns::default();
    for (unit, r) in records.iter().enumerate() {
        for t in Timevar::listed(r.timevars().unwrap_or_default()) {
            c.unit.push(unit as u32);
            c.name.push(strings.id(&t.name));
            c.wall_ns.push(t.wall_ns);
            c.ggc_bytes.push(t.ggc_bytes);
        }
    }
    c
}

/// The functions of `optimized` and `unoptimized` by their numbers, with
/// what they request.
fn function_facts(
    optimized: &FunctionColumns,
    unoptimized: &UnoptimizedColumns,
    functions: &Functions,
    strings: &[String],
) -> Vec<FunctionFact> {
    struct Of {
        name: Sid,
        file: Sid,
        passes_ns: u64,
        body_ns: u64,
        units: BTreeSet<u32>,
    }
    let mut by_key: HashMap<Sid, Of> = HashMap::new();
    for i in 0..optimized.key.len() {
        let of = by_key.entry(optimized.key[i]).or_insert_with(|| Of {
            name: optimized.name[i],
            file: optimized.file[i],
            passes_ns: 0,
            body_ns: 0,
            units: BTreeSet::new(),
        });
        of.passes_ns += optimized.passes_ns[i];
        of.body_ns += optimized.body_ns[i];
        of.units.insert(optimized.unit[i]);
    }
    for i in 0..unoptimized.key.len() {
        by_key.entry(unoptimized.key[i]).or_insert_with(|| Of {
            name: unoptimized.name[i],
            file: unoptimized.file[i],
            passes_ns: 0,
            body_ns: 0,
            units: BTreeSet::new(),
        });
    }
    let name = |s: Sid| usize::try_from(s).ok().map(|s| strings[s].clone());
    let mut facts: Vec<FunctionFact> = by_key
        .into_iter()
        .map(|(key, of)| {
            // As the HTML report has it: all units' bodies, where known.
            let bodies = usize::try_from(key)
                .ok()
                .and_then(|k| functions.bodies.get(k))
                .and_then(|b| b.as_ref());
            let body_ns = of.body_ns.max(bodies.map_or(0, |b| b.ns));
            let units = (of.units.len() as u32).max(bodies.map_or(0, |b| b.units));
            FunctionFact {
                name: name(of.name).unwrap_or_default(),
                itself_ns: of.passes_ns + body_ns,
                units,
                file: name(of.file),
            }
        })
        .collect();
    facts.sort_by(|a, b| {
        b.itself_ns
            .cmp(&a.itself_ns)
            .then_with(|| a.name.cmp(&b.name))
    });
    facts
}

/// The headers the project includes, by the front end's time for them and
/// what they include.
/// Templates with the optimization of their instances, by their time.
fn template_facts(
    mut facts: Vec<requests::TemplateFact>,
    functions: &Functions,
) -> Vec<requests::TemplateFact> {
    let back: HashMap<&str, u64> = functions
        .groups
        .iter()
        .map(|g| (g.name.as_str(), g.passes_ns))
        .collect();
    for t in &mut facts {
        t.back_ns = back.get(t.name.as_str()).copied().unwrap_or(0);
    }
    let time = |t: &requests::TemplateFact| t.own_ns + t.back_ns;
    facts.sort_by(|a, b| time(b).cmp(&time(a)).then_with(|| a.name.cmp(&b.name)));
    facts
}

fn header_facts(
    headers: &[HeaderTotal],
    fronts: &[Vec<crate::headers::HeaderFront>],
) -> Vec<HeaderFact> {
    let mut facts: Vec<HeaderFact> = headers
        .iter()
        .zip(fronts)
        .filter(|(h, _)| h.included_by_project && !h.is_source)
        .map(|(h, fronts)| {
            let mut itself = crate::headers::Time {
                ns: h.own_ns,
                ..Default::default()
            };
            let mut back_ns = 0;
            for f in fronts {
                itself.add(f.own);
                back_ns += f.back_own;
            }
            HeaderFact {
                path: h.path.clone(),
                units: h.units_including,
                itself,
                back_ns,
                bytes: h.bytes,
            }
        })
        .collect();
    let time = |h: &HeaderFact| h.itself.ns + h.back_ns;
    facts.sort_by(|a, b| time(b).cmp(&time(a)).then_with(|| a.path.cmp(&b.path)));
    facts
}
