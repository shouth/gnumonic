// SPDX-License-Identifier: Apache-2.0
//
// Templates with what they make the front end process, over all units; and where
// in the source the functions came to be processed.
//
// A template's instance needs others, which need others: each takes little, but
// what starts with one, or ends up in one, can take a lot. GCC tells through
// which instances and from which place in the source each came to be processed
// (see the plugin's "Template requests").
//
// The front end's time is that of samples, scaled in each unit to the time that
// was measured of its front end. A template's time is divided among its
// instances and what those request, but what several templates lead to is in the
// time of each, so the times of templates overlap. GCC tells only the first to
// need an instance, which need not be the same in all units.
//
// Which instances there are, and in which units, is known exactly: of functions
// those with a body, of classes and variables those that GCC lists. What is only
// matched is known from samples alone, and so is which classes and variables are
// on a way.

use std::collections::HashMap;

use serde::Serialize;

use crate::copies::Copies;
use crate::functions::{Functions, Row as FunctionRow, group_key};
use crate::invocation::{self, BodyKind, Invocation, Phase, RequestKind};
use crate::limits::{Limit, Limits};
use crate::paths::Project;
use crate::records::in_parallel;
use crate::strings::{Sid, Strings};

/// Below this many samples a template's time says little.
const MIN_SAMPLES: u64 = 30;
/// Parts of a tree smaller than this share of the whole are counted together.
const MIN_SHARE: u64 = 100;
/// But for the few largest of a part this many times as large as that.
const LARGE_PART: u64 = 5;
const FEW: usize = 5;

/// Kinds that samples are told by: what was being processed.
const KINDS: usize = 4;
const MATCHING: usize = 2;

fn kind_index(kind: RequestKind) -> Option<usize> {
    match kind {
        RequestKind::Function => Some(0),
        RequestKind::Class => Some(1),
        RequestKind::Template => Some(2),
        RequestKind::Variable => Some(3),
        RequestKind::Place | RequestKind::File => None,
    }
}

/// Units: most parts are of one, so that is small.
#[derive(Debug, Clone, Default, PartialEq)]
enum Units {
    #[default]
    None,
    One(u32),
    /// As bits.
    Many(Vec<u64>),
}

impl Units {
    fn one(unit: u32) -> Self {
        Units::One(unit)
    }

    fn bits(unit: u32) -> Vec<u64> {
        let mut bits = vec![0; unit as usize / 64 + 1];
        bits[unit as usize / 64] = 1 << (unit % 64);
        bits
    }

    fn add(&mut self, other: &Units) {
        match (&mut *self, other) {
            (_, Units::None) => {}
            (Units::None, _) => *self = other.clone(),
            (Units::One(a), Units::One(b)) if a == b => {}
            (Units::One(a), _) => {
                let mut bits = Units::Many(Units::bits(*a));
                bits.add(other);
                *self = bits;
            }
            (Units::Many(bits), Units::One(b)) => {
                let b = *b as usize;
                if bits.len() <= b / 64 {
                    bits.resize(b / 64 + 1, 0);
                }
                bits[b / 64] |= 1 << (b % 64);
            }
            (Units::Many(bits), Units::Many(more)) => {
                if bits.len() < more.len() {
                    bits.resize(more.len(), 0);
                }
                for (a, b) in bits.iter_mut().zip(more) {
                    *a |= b;
                }
            }
        }
    }

    fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let (one, bits) = match self {
            Units::None => (None, &[][..]),
            Units::One(u) => (Some(*u), &[][..]),
            Units::Many(bits) => (None, &bits[..]),
        };
        let many = bits.iter().enumerate().flat_map(|(i, &b)| {
            (0..64)
                .filter(move |j| b & (1 << j) != 0)
                .map(move |j| (i * 64 + j) as u32)
        });
        one.into_iter().chain(many)
    }

    fn count(&self) -> u32 {
        match self {
            Units::None => 0,
            Units::One(_) => 1,
            Units::Many(bits) => bits.iter().map(|b| b.count_ones()).sum(),
        }
    }
}

/// What a node is of: a template or function (by name), or a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Item {
    Template(u32),
    Place(u32),
}

/// A request over all units. The time is of itself, without those below.
#[derive(Debug)]
struct Node {
    parent: Option<u32>,
    item: Item,
    front: [u64; KINDS],
    samples: u64,
    units: Units,
}

#[derive(Default)]
struct Merged {
    nodes: Vec<Node>,
    index: HashMap<(Option<u32>, Item), u32>,
}

impl Merged {
    fn at(&mut self, parent: Option<u32>, item: Item, unit: &Units) -> u32 {
        // A template that needs its own instances is one part of the way.
        if let Some(p) = parent.filter(|&p| self.nodes[p as usize].item == item) {
            return p;
        }
        let nodes = &mut self.nodes;
        let at = *self.index.entry((parent, item)).or_insert_with(|| {
            nodes.push(Node {
                parent,
                item,
                front: [0; KINDS],
                samples: 0,
                units: Units::default(),
            });
            nodes.len() as u32 - 1
        });
        self.nodes[at as usize].units.add(unit);
        at
    }
}

/// Rows of a tree, parents first.
#[derive(Debug, Default, Serialize)]
pub struct TreeColumns {
    /// Delta-coded (crate::columns), as `name`: in a tree written parents
    /// first, both change little from row to row.
    #[serde(serialize_with = "crate::columns::delta")]
    parent: Vec<i64>,
    /// INSTANCE (or a template), PLACE, LEFT_OUT or MATCHES.
    what: Vec<u8>,
    /// The name in the report's strings; of what is left out, how many it is.
    #[serde(serialize_with = "crate::columns::delta")]
    name: Vec<Sid>,
    /// Of a function that some unit optimizes: its number, -1 without one.
    key: Vec<Sid>,
    /// Of a line, or of a function a line is in: the line, else 0.
    line: Vec<i64>,
    /// Of a line: what is written there (an index into the report's strings),
    /// else -1.
    text: Vec<Sid>,
    /// The front end's time, with what is below; the part of it that is
    /// estimated from samples, and how many those are.
    ns: Vec<u64>,
    estimated_ns: Vec<u64>,
    samples: Vec<u64>,
    /// The units that have it, where that is known exactly; -1 elsewhere.
    units: Vec<i64>,
}

const INSTANCE: u8 = 0;
const PLACE: u8 = 1;
const LEFT_OUT: u8 = 2;
/// The arguments a template is matched with.
const MATCHES: u8 = 3;

/// Templates, with what is requested from them on.
#[derive(Debug, Default, Serialize)]
pub struct RequestColumns {
    name: Vec<Sid>,
    /// The front end's time with all it requests, by what was being processed:
    /// functions, classes, matching of templates' arguments, variables.
    front: [Vec<u64>; KINDS],
    /// Without what it requests.
    own_ns: Vec<u64>,
    samples: Vec<u64>,
    units: Vec<u32>,
    /// What its instances are: 0 functions, 1 classes, 3 variables; 2 when it is
    /// only matched.
    kind: Vec<u8>,
    /// Where it is defined.
    file: Vec<Sid>,
    line: Vec<i64>,
    /// Distinct instances: functions, classes and variables.
    instances: Vec<u32>,
    /// The part of the front end's time in instances that several units have.
    several_ns: Vec<u64>,
    /// Those that are left out for having few samples, and those by the limit.
    few_samples: usize,
    omitted: usize,
    /// All of the front end's time with requests, and how many samples tell it.
    all_ns: u64,
    all_samples: u64,
}

impl RequestColumns {
    /// The files the templates are defined in.
    pub fn files(&self) -> &[Sid] {
        &self.file
    }
}

/// What is told of a template by its instances.
struct InstancesTold {
    instantiated: u32,
    kind: Option<usize>,
    file: Option<u32>,
    line: i64,
}

/// A template as a text report lists it.
#[derive(Debug, Clone)]
pub struct TemplateFact {
    pub name: String,
    /// The front end's time with what it requests, without, and the samples
    /// that tell it.
    pub ns: u64,
    pub own_ns: u64,
    pub samples: u64,
    /// Optimizing its instances that are functions: measured.
    pub back_ns: u64,
    pub units: u32,
    pub instances: u32,
    pub file: Option<String>,
}

/// What only the page of a template shows.
#[derive(Debug, Default, Serialize)]
pub struct TemplateDetails {
    /// Its instances and what they request.
    down: TreeColumns,
    /// What requests it, by templates.
    up: TreeColumns,
    /// The time of its instances and what they request in each unit that has
    /// any, sampled or not.
    units: UnitTimes,
    /// Where its instances that are functions are requested from first.
    origins: TemplateOrigins,
}

/// Where a template's instances that are functions are requested from first
/// (as GCC's "required from here" tells), by place: the place, what is
/// written there and the function around it (of the strings, or -1), what
/// the units it is the place of take for those instances (their bodies and
/// optimizing them), in how many units, and which of its functions those are
/// with that time each. The most first; those left out counted.
#[derive(Debug, Default, Serialize)]
pub struct TemplateOrigins {
    place: Vec<i64>,
    text: Vec<i64>,
    function: Vec<i64>,
    ns: Vec<u64>,
    units: Vec<u32>,
    functions: Vec<Vec<Sid>>,
    function_ns: Vec<Vec<u64>>,
    /// Of each of those functions, the units, and what each takes for it.
    function_units: Vec<Vec<Vec<u32>>>,
    function_unit_ns: Vec<Vec<Vec<u64>>>,
    others: u32,
    others_ns: u64,
}

/// How many templates' details are made at once.
const TEMPLATES_AT_A_TIME: usize = 64;

/// How many places a template's page lists its instances are requested from.
const PLACES: usize = 50;

/// A tree of the parts of a template's time.
struct Part<T> {
    ns: u64,
    /// The part of it estimated from samples, and how many those are.
    estimated_ns: u64,
    samples: u64,
    units: Units,
    children: HashMap<T, Part<T>>,
}

impl<T> Default for Part<T> {
    fn default() -> Self {
        Part {
            ns: 0,
            estimated_ns: 0,
            samples: 0,
            units: Units::default(),
            children: HashMap::new(),
        }
    }
}

/// The number of the lines of several functions' bodies: those of a template,
/// which its instances have.
const SEVERAL: Sid = -2;

/// A unit's front end but for preprocessing, by the files it is for: the bodies
/// of the functions defined in it, the declarations in it (estimated), and what
/// its lines request, which is the bodies of templates' instances and what is
/// needed for them outside of bodies (estimated). Preprocessing, garbage
/// collection and gnumonic's own time are apart.
#[derive(Debug, Default, Serialize)]
pub struct UnitFrontEnd {
    /// What is left of the front end's time without preprocessing, function
    /// bodies, garbage collection and gnumonic's own; measured, and divided as
    /// the samples outside of bodies tell.
    rest_ns: u64,
    /// FILE (a name of the report's strings), DECLARATIONS, WITHIN (a function
    /// whose body what is below is in; -1 for none), BODY (of the function
    /// above), FUNCTION (one whose lines are not known), LINE,
    /// INSTANCE, LEFT_OUT, UNDIVIDED (what samples do not tell of), OUTSIDE
    /// (the files from outside of the project, below it); the names of
    /// functions and instances are of the report's strings.
    tree: TreeColumns,
    /// Optimizing the functions, each where `tree` has its body, as `tree` is
    /// (but DECLARATIONS and UNDIVIDED); BODY is optimizing the function above.
    back: TreeColumns,
}

const FILE: u8 = 4;
const DECLARATIONS: u8 = 5;
const FUNCTION: u8 = 9;
const UNDIVIDED: u8 = 10;
/// The function a line is in (with its line), or none.
const WITHIN: u8 = 11;
const LINE: u8 = 6;
/// The files from outside of the project, together.
const OUTSIDE: u8 = 12;
/// A function's body.
const BODY: u8 = 13;

/// A part of a unit's front end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Here {
    /// Of the unit's own table of files.
    File(u32),
    /// A function's body.
    Body,
    /// A function (with no lines known): its name in Functions, and its number.
    Function(u32, Sid),
    Declarations,
    /// The function whose body a place is in (its row in the unit's
    /// functions), or none.
    Within(Option<u32>),
    Line(i64),
    Instance(u32),
    Undivided,
    /// The files from outside of the project.
    Outside,
    /// What GCC tells no place in the source of.
    Nowhere,
}

/// What the files of a report are: of the project or not, and those that have
/// a page (as shown).
pub struct Files<'a> {
    pub project: &'a Project,
    pub pages: &'a std::collections::HashSet<&'a str>,
    /// Whether the trees are made, or only the totals by file and function.
    pub trees: bool,
}

/// What a function requests in one unit.
#[derive(Default)]
struct UnitRequestsOf {
    /// The time of its bodies, all of them.
    body_ns: u64,
    tree: Part<Here>,
    /// Optimizing the same, as `tree` is.
    back: Part<Here>,
    /// The instances its lines request first, and from which.
    lines: Vec<(u32, i64)>,
    /// Of the unit's files.
    file: Option<u32>,
}

/// What a function requests, over all units.
#[derive(Default)]
struct Requests {
    tree: Part<Here>,
    /// Optimizing the same, as `tree` is.
    back: Part<Here>,
    /// By instance its lines request first: from which line, in which units.
    lines: HashMap<u32, HashMap<i64, Units>>,
    file: Option<String>,
    /// The front end's time for it in each unit: its bodies there and what it
    /// requests there.
    by_unit: UnitTimes,
}

/// Each unit's part of a time: the unit (its record), the time, the part of
/// it estimated from samples, and how many those are; by unit.
#[derive(Debug, Default, Serialize)]
pub struct UnitTimes {
    unit: Vec<u32>,
    ns: Vec<u64>,
    estimated_ns: Vec<u64>,
    samples: Vec<u64>,
}

impl UnitTimes {
    fn push(&mut self, unit: u32, (ns, estimated_ns, samples): (u64, u64, u64)) {
        self.unit.push(unit);
        self.ns.push(ns);
        self.estimated_ns.push(estimated_ns);
        self.samples.push(samples);
    }

    fn sorted(self) -> Self {
        let mut order: Vec<usize> = (0..self.unit.len()).collect();
        order.sort_by_key(|&i| self.unit[i]);
        let mut out = UnitTimes::default();
        for i in order {
            out.push(
                self.unit[i],
                (self.ns[i], self.estimated_ns[i], self.samples[i]),
            );
        }
        out
    }
}

/// What functions request, by their number.
pub struct FunctionsRequests(HashMap<Sid, Requests>);

/// Of the tree of what a function requests: the time of what it requests,
/// the part estimated and of how many samples; all of it but its body, which
/// is measured (of an instance, what is of no instance it requests and not
/// estimated). None when it requests no instance.
fn requested(tree: &Part<Here>) -> Option<(u64, u64, u64)> {
    if !tree.children.keys().any(|h| matches!(h, Here::Instance(_))) {
        return None;
    }
    let body = tree.children.get(&Here::Body);
    let below = tree
        .children
        .values()
        .fold((0, 0), |(a, b), p| (a + p.ns, b + p.estimated_ns));
    let own = tree.ns.saturating_sub(below.0);
    let own_estimated = tree.estimated_ns.saturating_sub(below.1);
    let measured = own.saturating_sub(own_estimated) + body.map_or(0, |b| b.ns);
    let ns = tree.ns.saturating_sub(measured);
    let estimated_ns = tree
        .estimated_ns
        .saturating_sub(body.map_or(0, |b| b.estimated_ns));
    let samples = tree.samples.saturating_sub(body.map_or(0, |b| b.samples));
    (ns > 0).then_some((ns, estimated_ns, samples))
}

impl FunctionsRequests {
    /// Of the functions of `keys`: what each requests, in all.
    pub fn totals(&self, keys: &std::collections::HashSet<Sid>) -> RequestedTotals {
        let mut totals = RequestedTotals::default();
        let mut list: Vec<_> = self
            .0
            .iter()
            .filter(|(key, _)| keys.contains(key))
            .collect();
        list.sort_by_key(|(key, _)| **key);
        for (key, requests) in list {
            if let Some((ns, estimated_ns, samples)) = requested(&requests.tree) {
                totals.key.push(*key);
                totals.ns.push(ns);
                totals.estimated_ns.push(estimated_ns);
                totals.samples.push(samples);
            }
        }
        totals
    }
}

/// What a function requests, as written: its body (BODY), and the instances
/// it requests (INSTANCE, LEFT_OUT), with the line of the function's that
/// requests each first in most units, and its text.
#[derive(Debug, Default, Serialize)]
pub struct FunctionRequests {
    /// Names are of the report's strings; no rows when what it requests is
    /// less than SMALL_REQUESTS. BODY is its own body, an instance's own time
    /// is that not below it; what is in it and its requests in turn, all of
    /// it, as far as the limit of front-end trees keeps.
    tree: TreeColumns,
    /// Optimizing the same, as `tree` is: BODY is optimizing it, of an
    /// instance what is not below it.
    back: TreeColumns,
    /// Of what its lines request: from how many other lines (in other units).
    other_lines: Vec<u32>,
    /// The front end's time for it in each unit: its body and what it requests.
    units: UnitTimes,
}

/// The functions whose number is a chunk's: number % FUNCTION_CHUNKS.
#[derive(Debug, Default, Serialize)]
pub struct FunctionRequestChunk {
    key: Vec<Sid>,
    requests: Vec<FunctionRequests>,
    /// Where functions are requested from first, in each unit.
    origin_key: Vec<Sid>,
    origins: Vec<OriginRows>,
}

/// Where in a unit's source what requests a function first starts (as GCC's
/// "required from here" tells), by place: the units that have it so. The
/// place is "file:line" of the report's strings, or -1 where GCC tells no file;
/// with what is written there and the function around it, or -1. Most units
/// first. Only units that do something for it: process its body or optimize it.
#[derive(Debug, Default, Serialize)]
pub struct OriginRows {
    place: Vec<i64>,
    text: Vec<i64>,
    function: Vec<i64>,
    units: Vec<Vec<u32>>,
    /// What each of those units takes for it: its body and optimizing it.
    ns: Vec<Vec<u64>>,
}

/// Of each function that requests any: the time of what it requests first,
/// the part of it estimated from samples, and how many those are.
#[derive(Debug, Default, Serialize)]
pub struct RequestedTotals {
    pub key: Vec<Sid>,
    pub ns: Vec<u64>,
    pub estimated_ns: Vec<u64>,
    pub samples: Vec<u64>,
}

/// What a function requests is told only when it is at least this long in
/// all: of less, samples tell little of the parts.
const SMALL_REQUESTS: u64 = 10_000_000;

/// How many units' front ends are made at once.
const BATCH: usize = 32;

/// How deep all units' front end and a header's are: of a unit's, its
/// files, functions in functions, a line and instances requested from it.
const MERGED_DEPTH: usize = 6;

/// How deep what a function requests is kept: the chains of what it requests
/// in turn, as deep as they go (the limit of front-end trees keeps the large).
const FUNCTION_REQUESTS_DEPTH: usize = 256;

/// How many parts what functions request is in.
pub const FUNCTION_CHUNKS: usize = 32;

/// A tree of front end to write: its rows, and the tables its files and
/// functions are of.
struct Tree<'a> {
    rest_ns: u64,
    rows: Vec<Row<Here>>,
    /// Optimizing the functions, each where `rows` has its body.
    back: Vec<Row<Here>>,
    files: &'a [String],
    within: &'a [(u32, Sid, i64, u32)],
    /// Whether it is of several units, which the rows tell.
    units: bool,
}

/// The files from outside of the project together under one part of a tree,
/// and what is of no place apart.
fn together_from_outside(part: &mut Part<Here>, files: &[String], project: &Project) {
    let mut outside = Part::default();
    for (here, file) in std::mem::take(&mut part.children) {
        let Here::File(f) = here else {
            part.children.insert(here, file);
            continue;
        };
        let path = &files[f as usize];
        if path == "?" {
            part.children.insert(Here::Nowhere, file);
        } else if project.contains(path) {
            part.children.insert(here, file);
        } else {
            outside.ns += file.ns;
            outside.estimated_ns += file.estimated_ns;
            outside.samples += file.samples;
            outside.units.add(&file.units);
            outside.children.insert(here, file);
        }
    }
    if outside.ns > 0 {
        part.children.insert(Here::Outside, outside);
    }
}

/// The front end of all units, and of each file that has a page; each is a
/// part of its own, read when a page shows it.
#[derive(Debug, Default)]
pub struct FrontEnds {
    pub all: UnitFrontEnd,
    /// The lines that request instances, with what they bring in.
    pub lines: RequestLines,
    /// What they request, in parts of LINE_CHUNK lines in their order.
    pub line_trees: Vec<LineTrees>,
    /// What templates' instances request, in TEMPLATE_CHUNKS parts.
    pub template_requests: Vec<TemplateRequestChunk>,
    of_files: HeaderTrees,
}

/// The lines of the sources that request instances of templates first, over
/// all units, with what that brings in: the front end's time for the
/// instances and all they request in turn (in part estimated from samples),
/// and optimizing the functions among them. Not the line's own parsing, nor
/// what was read or declared by including files; what a line of a function in
/// it (a lambda) requests is that line's. The largest first.
#[derive(Debug, Default, Serialize)]
pub struct RequestLines {
    /// Of the report's strings.
    pub file: Vec<Sid>,
    pub line: Vec<i64>,
    /// The function the line is in (of the report's strings), or -1.
    pub function: Vec<Sid>,
    /// What is written there, or -1.
    pub text: Vec<Sid>,
    pub front_ns: Vec<u64>,
    pub estimated_ns: Vec<u64>,
    pub samples: Vec<u64>,
    pub back_ns: Vec<u64>,
    /// The units in which it requests any.
    pub units: Vec<u32>,
}

/// How many lines' trees a part has.
pub const LINE_CHUNK: usize = 64;

/// In how many parts what templates' instances request is: by the number of
/// a template's name in the report's strings, % TEMPLATE_CHUNKS.
pub const TEMPLATE_CHUNKS: usize = 32;

/// What templates' instances request, over all units: in each unit, the
/// instances requested by its outermost instances (one in another of the same
/// template is it), and what they request in turn; not the template's own
/// time. Only of those that request at least SMALL_REQUESTS.
#[derive(Debug, Default, Serialize)]
pub struct TemplateRequestChunk {
    /// Of the report's strings.
    pub name: Vec<Sid>,
    /// The front end's, as a unit's tree is below an instance.
    pub front: Vec<TreeColumns>,
    /// Optimization's, as `front` is.
    pub back: Vec<TreeColumns>,
}

/// What lines (of `RequestLines`, in its order) request, over all units: the
/// instances and what they request in turn, as far as the limit of front-end
/// trees keeps; the front end's (as a unit's tree is below a line) and
/// optimization's, which has the same shape.
#[derive(Debug, Default, Serialize)]
pub struct LineTrees {
    pub front: Vec<TreeColumns>,
    pub back: Vec<TreeColumns>,
}

/// What a line requests in one unit or over several.
#[derive(Debug, Default, Clone)]
struct LineTimes {
    front_ns: u64,
    estimated_ns: u64,
    samples: u64,
    back_ns: u64,
}

impl LineTimes {
    fn add(&mut self, other: &LineTimes) {
        self.front_ns += other.front_ns;
        self.estimated_ns += other.estimated_ns;
        self.samples += other.samples;
        self.back_ns += other.back_ns;
    }
}

#[derive(Default)]
struct LineTotal {
    times: LineTimes,
    /// What it requests, of the front end and of optimization.
    front: Part<Here>,
    back: Part<Here>,
    units: u32,
    function: Option<String>,
}

impl std::ops::Deref for LineTotal {
    type Target = LineTimes;
    fn deref(&self) -> &LineTimes {
        &self.times
    }
}

impl LineTotal {
    fn add(&mut self, times: &LineTimes) {
        self.times.add(times);
    }
}

/// What a line requests in one unit: its times, the function it is in (a row
/// of the unit's bodies), and the trees of what it requests, of the front end
/// and of optimization, without what lines of functions in it (lambdas) do.
struct UnitLine {
    times: LineTimes,
    around: Option<u32>,
    front: Part<Here>,
    back: Part<Here>,
}

/// The lines of a unit's trees (its front end's and its optimization's, by
/// files) that request instances, by (file of the unit's table, line).
fn request_lines(front: &Part<Here>, back: &Part<Here>) -> Vec<((u32, i64), UnitLine)> {
    let mut found: HashMap<(u32, i64), UnitLine> = HashMap::new();
    fn walk(
        part: &Part<Here>,
        file: Option<u32>,
        around: Option<u32>,
        back: bool,
        found: &mut HashMap<(u32, i64), UnitLine>,
    ) {
        for (here, child) in &part.children {
            match *here {
                Here::File(f) => walk(child, Some(f), None, back, found),
                Here::Within(w) => walk(child, file, w.or(around), back, found),
                Here::Line(line) => {
                    let Some(file) = file else { continue };
                    let e = found.entry((file, line)).or_insert_with(|| UnitLine {
                        times: LineTimes::default(),
                        around,
                        front: Part::default(),
                        back: Part::default(),
                    });
                    // Less what lines of functions in it request: theirs.
                    let tree = if back { &mut e.back } else { &mut e.front };
                    tree.add_time(child.ns, child.estimated_ns, child.samples);
                    for (h, c) in &child.children {
                        match h {
                            Here::Within(_) => {
                                tree.ns -= c.ns;
                                tree.estimated_ns -= c.estimated_ns;
                                tree.samples -= c.samples;
                            }
                            _ => tree.children.entry(*h).or_default().merge(
                                c,
                                &|h| h,
                                &Units::default(),
                            ),
                        }
                    }
                    walk(child, Some(file), around, back, found);
                }
                _ => {}
            }
        }
    }
    walk(front, None, None, false, &mut found);
    walk(back, None, None, true, &mut found);
    for line in found.values_mut() {
        line.times.front_ns = line.front.ns;
        line.times.estimated_ns = line.front.estimated_ns;
        line.times.samples = line.front.samples;
        line.times.back_ns = line.back.ns;
    }
    found.into_iter().collect()
}

/// The front end of each file that has a page, as that of a unit is: read
/// when a header's page shows it.
#[derive(Debug, Default, Serialize)]
pub struct HeaderTrees {
    /// Names of the report's strings.
    files: Vec<Sid>,
    trees: Vec<UnitFrontEnd>,
}

impl FrontEnds {
    /// Those of the files, for a part of their own.
    pub fn take_files(&mut self) -> HeaderTrees {
        std::mem::take(&mut self.of_files)
    }
}

/// The front end's time in a unit for a file (but reading it), as a unit's
/// front end tells.
#[derive(Debug, Clone)]
pub struct FileFrontEnd {
    /// As shown.
    pub path: String,
    pub ns: u64,
    pub estimated_ns: u64,
    pub samples: u64,
    /// Optimizing the functions whose bodies are in it, but instances.
    pub back_ns: u64,
}

/// What a unit's front end has of each file, and where it has each function:
/// the file its body is under (of an instance, the one that requests it
/// first), by index in the record's functions. Both are empty for a unit whose
/// front end is not told by files (C).
#[derive(Debug, Clone, Default)]
pub struct UnitFiles {
    pub files: Vec<FileFrontEnd>,
    pub placed: Vec<Option<invocation::Name>>,
    /// Of an instance, the line of that file that requests it first.
    pub placed_line: Vec<Option<i64>>,
}

/// Of the time under a file, what is of the file itself, as including it
/// brings it: not the instances its lines request, which are where they are
/// requested first and so depend on what was requested before.
fn of_file_itself(path: &[Here]) -> Option<u32> {
    match path.first() {
        Some(&Here::File(file)) if !path.iter().any(|h| matches!(h, Here::Instance(_))) => {
            Some(file)
        }
        _ => None,
    }
}

/// Where the bodies of a unit's functions are: by file, (first line, last line,
/// row in `rows`).
struct Bodies {
    by_file: HashMap<u32, Vec<(i64, i64, u32)>>,
    /// (name in Functions, number, first line, file); of the lines of several
    /// functions' bodies, instances of a template, the number is SEVERAL and
    /// the name is of the template, in Functions' groups.
    rows: Vec<(u32, Sid, i64, u32)>,
    /// The row of each of the unit's functions, if its body has one.
    of_function: Vec<Option<u32>>,
}

impl Bodies {
    fn of(
        r: &Invocation,
        rows: &[FunctionRow],
        functions: &Functions,
        files: &mut Strings,
    ) -> Self {
        let mut bodies = Bodies {
            by_file: HashMap::new(),
            rows: Vec::new(),
            of_function: vec![None; rows.len()],
        };
        let mut seen: HashMap<(u32, i64, i64), u32> = HashMap::new();
        // Instances of a template have its body's lines: named as the
        // template, when its definition is there.
        for instances in [false, true] {
            for (i, (f, row)) in r.functions.iter().zip(rows).enumerate() {
                let (Some(body), Some(file)) = (f.body, row.file) else {
                    continue;
                };
                if body.end_line < f.line || (body.kind == BodyKind::Instance) != instances {
                    continue;
                }
                let file = files.number(&functions.files[file as usize]);
                let next = bodies.rows.len() as u32;
                let at = *seen.entry((file, f.line, body.end_line)).or_insert(next);
                bodies.of_function[i] = Some(at);
                let key = row.key.map_or(-1, Sid::from);
                if at != next {
                    // The number is of what GCC makes of the body, like a
                    // constructor's variants; of several instances, none's.
                    let known = &mut bodies.rows[at as usize];
                    if known.1 == -1 {
                        known.1 = key;
                    } else if key >= 0 && known.1 >= 0 && known.1 != key {
                        *known = (row.group, SEVERAL, known.2, known.3);
                    }
                    continue;
                }
                let ranges = bodies.by_file.entry(file).or_default();
                ranges.push((f.line, body.end_line, at));
                bodies.rows.push((row.name, key, f.line, file));
            }
        }
        bodies
    }

    /// The functions whose bodies a line is in, the outermost first.
    fn around(&self, file: u32, line: i64) -> Vec<u32> {
        let Some(ranges) = self.by_file.get(&file) else {
            return Vec::new();
        };
        let mut around: Vec<_> = ranges
            .iter()
            .filter(|r| r.0 <= line && line <= r.1)
            .collect();
        around.sort_by_key(|r| (std::cmp::Reverse(r.1 - r.0), r.0));
        around.into_iter().map(|r| r.2).collect()
    }

    /// The path down to a line: the functions it is in, or that it is in
    /// none. A function in another (a lambda) is under the line it starts at.
    fn path_to(&self, file: u32, line: i64, path: &mut Vec<Here>) {
        let around = self.around(file, line);
        if around.is_empty() {
            path.push(Here::Within(None));
        }
        for (n, f) in around.into_iter().enumerate() {
            if n > 0 {
                path.push(Here::Line(self.rows[f as usize].2));
            }
            path.push(Here::Within(Some(f)));
        }
    }

    /// The innermost function whose body a line is in.
    #[cfg(test)]
    fn within(&self, file: u32, line: i64) -> Option<u32> {
        self.around(file, line).last().copied()
    }
}

/// The lines of source files as the build read them, for what a report shows
/// of them: of the project's, as kept; of others, as they are now, unless
/// they changed since the build started.
pub struct Sources<'a> {
    root: std::path::PathBuf,
    copies: &'a Copies,
    since: Option<std::time::SystemTime>,
    files: HashMap<String, Option<Vec<String>>>,
    /// Whether anything is told of what is written in files.
    told: bool,
}

impl<'a> Sources<'a> {
    pub fn new(
        root: &std::path::Path,
        copies: &'a Copies,
        since: Option<std::time::SystemTime>,
    ) -> Self {
        Sources {
            root: root.to_owned(),
            copies,
            since,
            files: HashMap::new(),
            told: true,
        }
    }

    /// Telling nothing of what is written in files.
    pub fn untold(mut self) -> Self {
        self.told = false;
        self
    }

    /// A line, without the space around it and cut to a length.
    fn line(&mut self, path: &str, line: i64) -> Option<String> {
        const LONGEST: usize = 120;
        if !self.told {
            return None;
        }
        let root = &self.root;
        let (copies, since) = (self.copies, self.since);
        let lines = self.files.entry(path.to_owned()).or_insert_with(|| {
            let path = root.join(path);
            let text = match copies.of(&path) {
                Some(_) => copies.text(&path)?,
                None => {
                    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
                    if since.is_none_or(|since| modified > since) {
                        return None;
                    }
                    std::fs::read_to_string(&path).ok()?
                }
            };
            Some(text.lines().map(str::to_owned).collect())
        });
        let index = usize::try_from(line).ok()?.checked_sub(1)?;
        let text = lines.as_ref()?.get(index)?.trim();
        Some(match text.char_indices().nth(LONGEST) {
            Some((at, _)) => format!("{}…", &text[..at]),
            None => text.to_owned(),
        })
    }
}

/// Nodes of units: (unit, node).
type Found = Vec<(u32, u32)>;

/// The templates of a build.
pub struct Analysis<'a> {
    names: Vec<String>,
    places: Vec<String>,
    merged: Merged,
    instances: Vec<Instance>,
    instance_names: Names<'a>,
    files: Vec<String>,
    units: Vec<UnitRequests<'a>>,
    /// For functions that some unit optimizes: the units that have each place.
    origins: HashMap<u32, HashMap<u32, Units>>,
    /// What each unit takes for a function (its body and optimizing it), by
    /// key and unit; of those with any.
    time_in: HashMap<(u32, u32), u64>,
    /// The bodies of functions in each file: (first line, last line, name in
    /// Functions).
    bodies: HashMap<u32, Vec<(i64, i64, u32)>>,
}

/// The name of an instance, by where it is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Name {
    /// Of a function, as in Functions.
    Function(u32),
    /// Of a class: what it is told by in all units (see Requests::classes).
    Class(u64),
    /// As records have it.
    Record(u32),
    /// Of a template with the arguments it is matched with.
    Match(u32),
}

/// The names of instances; there are a lot of them.
#[derive(Default)]
struct Names<'a> {
    functions: &'a [String],
    records: Vec<&'a str>,
    index: HashMap<&'a str, u32>,
    /// Those that a record names.
    classes: HashMap<u64, &'a str>,
    matches: Strings,
}

impl<'a> Names<'a> {
    fn record(&mut self, name: &'a str) -> Name {
        let records = &mut self.records;
        Name::Record(*self.index.entry(name).or_insert_with(|| {
            records.push(name);
            records.len() as u32 - 1
        }))
    }

    fn of(&self, name: Name) -> &str {
        match name {
            Name::Function(n) => &self.functions[n as usize],
            Name::Class(id) => self.classes.get(&id).copied().unwrap_or("?"),
            Name::Record(n) => self.records[n as usize],
            Name::Match(n) => &self.matches.table[n as usize],
        }
    }
}

/// What an instance is told by: the same in several units has the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct InstanceKey {
    kind: usize,
    name: Name,
    file: Option<u32>,
    line: i64,
}

/// An instance over all units: a function, class or variable with its
/// arguments, or the matching of a template with some.
#[derive(Debug)]
struct Instance {
    key: InstanceKey,
    template: u32,
    file: Option<u32>,
    line: i64,
    front_ns: u64,
    /// The units where it is instantiated; none of what is only matched.
    units: Units,
    /// The functions it is; several when they share their name and place.
    keys: Vec<u32>,
}

impl Instance {
    fn key(&self) -> Sid {
        match self.keys.as_slice() {
            [key] => Sid::from(*key),
            _ => -1,
        }
    }
}

/// A class is told by its name alone.
fn key_of(kind: usize, name: Name, (file, line): (Option<u32>, i64)) -> InstanceKey {
    let place = match name {
        Name::Class(_) => (None, 0),
        _ => (file, line),
    };
    InstanceKey {
        kind,
        name,
        file: place.0,
        line: place.1,
    }
}

/// Numbers instances in the order they come.
#[derive(Default)]
struct Instances {
    list: Vec<Instance>,
    index: HashMap<InstanceKey, u32>,
}

impl Instances {
    fn number(&mut self, key: InstanceKey, template: u32, (file, line): (Option<u32>, i64)) -> u32 {
        let list = &mut self.list;
        *self.index.entry(key).or_insert_with(|| {
            list.push(Instance {
                key,
                template,
                file,
                line,
                front_ns: 0,
                units: Units::default(),
                keys: Vec::new(),
            });
            list.len() as u32 - 1
        })
    }
}

/// A record's requests, with what its items are.
struct UnitRequests<'a> {
    /// Its index in the records.
    record: usize,
    nodes: &'a [(i64, usize, u64, u64, u64, u64)],
    /// The file and line of each place or file.
    places: Vec<Option<(Option<u32>, i64)>>,
    /// Instance or place of each item.
    items: Vec<Option<Of>>,
    scale: f64,
    unit: Units,
}

/// A part of a template's tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Step {
    Instance(u32),
    /// What is only matched is together.
    Matches,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Of {
    Instance(u32),
    Place(u32),
}

impl UnitRequests<'_> {
    /// What is on the way from a node up, itself first.
    fn way_up(&self, node: usize, way: &mut Vec<Of>) {
        way.clear();
        let mut at = node as i64;
        while let Ok(n) = usize::try_from(at) {
            way.extend(self.items[self.nodes[n].1]);
            at = self.nodes[n].0;
        }
    }

    /// The front end's time at a node.
    fn front_ns(&self, node: usize) -> u64 {
        (self.nodes[node].2 as f64 * self.scale) as u64
    }
}

/// Merges the units' requests.
pub fn analyze<'a>(
    records: &'a [Invocation],
    functions: &'a Functions,
    project: &Project,
) -> Analysis<'a> {
    let mut names = Strings::default();
    let mut places = Strings::default();
    let mut files = Strings::default();
    let mut instance_names = Names {
        functions: &functions.names,
        ..Default::default()
    };
    let mut merged = Merged::default();
    let mut instances = Instances::default();
    // The template of each instance's name.
    let mut template_of: HashMap<Name, u32> = HashMap::new();
    let mut units = Vec::new();
    let mut origins: HashMap<u32, HashMap<u32, Units>> = HashMap::new();
    let mut time_in: HashMap<(u32, u32), u64> = HashMap::new();
    let mut bodies: HashMap<u32, Vec<(i64, i64, u32)>> = HashMap::new();
    for (r, rows) in records.iter().zip(&functions.rows) {
        for (f, row) in r.functions.iter().zip(rows) {
            let (Some(body), Some(file)) = (f.body, row.file) else {
                continue;
            };
            if body.kind == BodyKind::Instance || body.end_line < f.line {
                continue;
            }
            let file = files.number(&functions.files[file as usize]);
            bodies
                .entry(file)
                .or_default()
                .push((f.line, body.end_line, row.name));
        }
    }
    for list in bodies.values_mut() {
        list.sort_unstable();
        list.dedup();
    }
    for (unit, (r, rows)) in records.iter().zip(&functions.rows).enumerate() {
        let Some(req) = &r.requests else { continue };
        let of_unit = Units::one(unit as u32);
        let paths: Vec<u32> = req
            .files
            .iter()
            .map(|f| files.number(&project.display(&r.process.cwd, f)))
            .collect();
        // Template and place of each class template, and that of each class.
        let class_templates: Vec<(u32, (Option<u32>, i64))> = req
            .class_templates
            .iter()
            .map(|(name, file, line)| {
                let path = project.display(&r.process.cwd, file);
                let file = (!file.is_empty()).then(|| files.number(&path));
                (names.number(&group_key(name).0), (file, *line))
            })
            .collect();
        let class_of: HashMap<u64, usize> = req.classes.iter().map(|&(of, id)| (id, of)).collect();
        let items: Vec<Option<Of>> = req
            .items
            .iter()
            .map(|item| {
                let file = usize::try_from(item.file).ok().map(|f| paths[f]);
                let Some(kind) = kind_index(item.kind) else {
                    let path = file.map_or("?", |f| &files.table[f as usize]);
                    let place = item.kind == RequestKind::Place;
                    return place
                        .then(|| Of::Place(places.number(&format!("{path}:{}", item.line))));
                };
                let row = usize::try_from(item.function)
                    .ok()
                    .and_then(|row| rows.get(row));
                let name = match row {
                    Some(row) => Name::Function(row.name),
                    None if item.identity != 0 => {
                        instance_names
                            .classes
                            .entry(item.identity)
                            .or_insert(&item.name);
                        Name::Class(item.identity)
                    }
                    None if item.arguments.is_empty() => instance_names.record(&item.name),
                    // By the arguments; which of its specializations is
                    // matched, the place tells.
                    None => {
                        let template = group_key(&item.name).0;
                        let name = format!("{template} with <{}>", item.arguments);
                        Name::Match(instance_names.matches.number(&name))
                    }
                };
                let class = class_of.get(&item.identity);
                let template = *template_of
                    .entry(name)
                    .or_insert_with(|| match (row, class) {
                        (Some(row), _) => names.number(&functions.group_names[row.group as usize]),
                        (None, Some(&of)) => class_templates[of].0,
                        _ => names.number(&group_key(&item.name).0),
                    });
                let place = match (row, usize::try_from(item.function), class) {
                    (Some(row), Ok(f), _) => (
                        row.file.map(|f| files.number(&functions.files[f as usize])),
                        r.functions.list[f].line,
                    ),
                    (_, _, Some(&of)) => class_templates[of].1,
                    _ => (file, item.line),
                };
                let key = key_of(kind, name, place);
                let instance = instances.number(key, template, place);
                Some(Of::Instance(instance))
            })
            .collect();
        // The functions of templates with a body; GCC lists classes and variables.
        for ((f, row), request) in r.functions.iter().zip(rows).zip(&r.functions.requests) {
            let of_template = match f.body.map(|b| b.kind) {
                Some(BodyKind::Instance) => true,
                Some(BodyKind::Other) => *request >= 0,
                _ => false,
            };
            if !of_template {
                continue;
            }
            let name = Name::Function(row.name);
            let template = *template_of
                .entry(name)
                .or_insert_with(|| names.number(&functions.group_names[row.group as usize]));
            let file = row.file.map(|f| files.number(&functions.files[f as usize]));
            let place = (file, f.line);
            let instance = instances.number(key_of(0, name, place), template, place);
            instances.list[instance as usize].units.add(&of_unit);
        }
        for &(of, id) in &req.classes {
            let (template, place) = class_templates[of];
            let name = Name::Class(id);
            let template = *template_of.entry(name).or_insert(template);
            let instance = instances.number(key_of(1, name, place), template, place);
            instances.list[instance as usize].units.add(&of_unit);
        }
        for &item in &req.instances {
            if let Some(Of::Instance(i)) = items[item] {
                instances.list[i as usize].units.add(&of_unit);
            }
        }
        let scale = scale(r);
        let places = req
            .items
            .iter()
            .map(|item| {
                let place = matches!(item.kind, RequestKind::Place | RequestKind::File);
                let file = usize::try_from(item.file).ok().map(|f| paths[f]);
                place.then_some((file, item.line))
            })
            .collect();
        let of_unit = UnitRequests {
            record: unit,
            nodes: &req.nodes,
            places,
            items,
            scale,
            unit: of_unit,
        };

        let mut nodes: Vec<Option<u32>> = Vec::with_capacity(req.nodes.len());
        let mut way = Vec::new();
        for (n, &(parent, item, _, samples, ..)) in req.nodes.iter().enumerate() {
            let parent = usize::try_from(parent).ok().and_then(|p| nodes[p]);
            let at = of_unit.items[item].map(|of| {
                let template = match of {
                    Of::Instance(i) => Item::Template(instances.list[i as usize].template),
                    Of::Place(p) => Item::Place(p),
                };
                merged.at(parent, template, &of_unit.unit)
            });
            nodes.push(at);
            let (Some(at), true) = (at, samples > 0) else {
                continue;
            };
            let ns = of_unit.front_ns(n);
            let node = &mut merged.nodes[at as usize];
            // At a place itself, what it requests is being looked up.
            node.front[kind_index(req.items[item].kind).unwrap_or(MATCHING)] += ns;
            node.samples += samples;
            of_unit.way_up(n, &mut way);
            for (i, &of) in way.iter().enumerate() {
                let Of::Instance(instance) = of else { continue };
                let instance = &mut instances.list[instance as usize];
                if !way[..i].contains(&of) {
                    instance.front_ns += ns;
                }
            }
        }
        for (f, row) in r.functions.iter().zip(rows) {
            let ns = f.body.map_or(0, |b| b.self_ns) + f.passes_ns;
            if let (Some(key), true) = (row.key, ns > 0) {
                *time_in.entry((key, unit as u32)).or_default() += ns;
            }
        }
        for (row, request) in rows.iter().zip(&r.functions.requests) {
            let (Ok(request), Some(key)) = (usize::try_from(*request), row.key) else {
                continue;
            };
            // Where it is requested from is told of units that do something for it.
            let done = time_in.contains_key(&(key, unit as u32));
            of_unit.way_up(request, &mut way);
            if let Some(Of::Instance(i)) = way.first() {
                let keys = &mut instances.list[*i as usize].keys;
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            if let (Some(Of::Place(place)), true) = (way.last(), done) {
                let places = origins.entry(key).or_default();
                places.entry(*place).or_default().add(&of_unit.unit);
            }
        }
        units.push(of_unit);
    }
    Analysis {
        names: names.table,
        places: places.table,
        merged,
        instances: instances.list,
        instance_names,
        files: files.table,
        units,
        origins,
        bodies,
        time_in,
    }
}

/// From the CPU time of a unit's samples to the time measured of its front end.
fn scale(r: &Invocation) -> f64 {
    let Some(req) = &r.requests else { return 0.0 };
    let sampled = req.lexing_ns + req.lost_ns + req.nodes.iter().map(|n| n.2).sum::<u64>();
    let of = |times: [(Phase, u64); 8]| {
        let found = times.iter().find(|(p, _)| *p == Phase::Frontend);
        found.map_or(0, |t| t.1)
    };
    let front = of(r.phases()).saturating_sub(of(r.gc_by_phase()) + of(r.own_by_phase()));
    match sampled {
        0 => 0.0,
        _ => front as f64 / sampled as f64,
    }
}

/// What is left of a unit's front end: without preprocessing, function bodies,
/// garbage collection and gnumonic's own time. As the HTML report's tree has it.
fn rest_ns(r: &Invocation) -> u64 {
    let of = |times: [(Phase, u64); 8]| {
        let found = times.iter().find(|(p, _)| *p == Phase::Frontend);
        found.map_or(0, |t| t.1)
    };
    let preprocessing: u64 = r
        .includes
        .iter()
        .flat_map(|i| &i.nodes)
        .filter(|n| n.1 < 0)
        .map(|n| n.2)
        .sum();
    let bodies: u64 = r
        .functions
        .iter()
        .filter_map(|f| f.body)
        .map(|b| b.self_ns)
        .sum();
    let known = of(r.gc_by_phase()) + of(r.own_by_phase()) + preprocessing + bodies;
    of(r.phases()).saturating_sub(known)
}

/// What a template or function adds up to.
#[derive(Debug, Clone, Default, PartialEq)]
struct Total {
    front: [u64; KINDS],
    own_ns: u64,
    samples: u64,
    units: Units,
}

impl Total {
    fn front_ns(&self) -> u64 {
        self.front.iter().sum()
    }
}

impl Analysis<'_> {
    /// The way from a node up, itself first.
    fn way_up(&self, node: u32) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(Some(node), |&n| self.merged.nodes[n as usize].parent)
    }

    fn item(&self, node: u32) -> Item {
        self.merged.nodes[node as usize].item
    }

    fn totals(&self) -> Vec<Total> {
        let mut totals = vec![Total::default(); self.names.len()];
        for instance in &self.instances {
            totals[instance.template as usize]
                .units
                .add(&instance.units);
        }
        let mut seen: Vec<u32> = Vec::new();
        for (at, node) in self.merged.nodes.iter().enumerate() {
            if let Item::Template(name) = node.item {
                let t = &mut totals[name as usize];
                t.own_ns += node.front.iter().sum::<u64>();
                // Also those that only match it.
                t.units.add(&node.units);
            }
            if node.samples == 0 {
                continue;
            }
            seen.clear();
            for up in self.way_up(at as u32) {
                let Item::Template(name) = self.merged.nodes[up as usize].item else {
                    continue;
                };
                // Counted once, however often it is on the way.
                if seen.contains(&name) {
                    continue;
                }
                seen.push(name);
                let t = &mut totals[name as usize];
                for (sum, ns) in t.front.iter_mut().zip(node.front) {
                    *sum += ns;
                }
                t.samples += node.samples;
            }
        }
        totals
    }

    /// The templates that a report has, with the trees of what each requests
    /// and what requests it.
    pub fn columns(
        &self,
        limits: &Limits,
        sources: &mut Sources<'_>,
        strings: &mut Strings,
        // Each template's details, by its row, as soon as they are made.
        emit: &mut dyn FnMut(usize, TemplateDetails),
    ) -> RequestColumns {
        let totals = self.totals();
        let mut c = RequestColumns {
            all_ns: self.merged.nodes.iter().flat_map(|n| n.front).sum(),
            all_samples: self.merged.nodes.iter().map(|n| n.samples).sum(),
            ..Default::default()
        };
        let mut order: Vec<u32> = (0..totals.len() as u32)
            .filter(|&t| totals[t as usize].samples >= MIN_SAMPLES)
            .collect();
        c.few_samples = totals.iter().filter(|t| t.samples > 0).count() - order.len();
        order.sort_by_key(|&t| {
            let total = &totals[t as usize];
            (std::cmp::Reverse(total.own_ns), &self.names[t as usize])
        });
        let kept = limits.get("templates").keep(order.len());
        c.omitted = order.len() - kept;
        order.truncate(kept);

        // Each with the nodes that are it or below it, and how far. Not where
        // it is below itself.
        let mut position: Vec<Option<u32>> = vec![None; totals.len()];
        for (i, &t) in order.iter().enumerate() {
            position[t as usize] = Some(i as u32);
        }
        let mut above: Vec<Vec<(u32, u32)>> = vec![Vec::new(); order.len()];
        let mut way: Vec<u32> = Vec::new();
        for (at, node) in self.merged.nodes.iter().enumerate() {
            if node.samples == 0 {
                continue;
            }
            way.clear();
            way.extend(self.way_up(at as u32));
            for (i, &up) in way.iter().enumerate() {
                let item = self.item(up);
                let Item::Template(name) = item else { continue };
                let Some(position) = position[name as usize] else {
                    continue;
                };
                if !way[i + 1..].iter().any(|&n| self.item(n) == item) {
                    above[position as usize].push((at as u32, i as u32));
                }
            }
        }
        let below = self.nodes_below(&position);

        let limit = limits.get("template-requests");
        let instance_limit = limits.get("template-instances");
        let indexes: Vec<usize> = (0..order.len()).collect();
        let rows_of = |&at: &usize| {
            let mut up = Part::default();
            for &(at_node, i) in &above[at] {
                let node = &self.merged.nodes[at_node as usize];
                let way: Vec<Item> = self.way_up(at_node).map(|n| self.item(n)).collect();
                let ns = node.front.iter().sum();
                // The units that have the template by this way, sampled or not.
                let here = self.way_up(at_node).nth(i as usize);
                let units = here.map_or(&node.units, |n| &self.merged.nodes[n as usize].units);
                up.add(way[i as usize + 1..].iter(), ns, node.samples, units);
            }
            let mut down = Part::default();
            let path_of = |&(unit, node): &(u32, u32)| {
                let unit = &self.units[unit as usize];
                (unit, self.path_below(unit, node as usize, order[at]))
            };
            let (sampled, others) = &below[at];
            let mut by_unit: HashMap<u32, (u64, u64)> = HashMap::new();
            for found in sampled {
                let (unit, path) = path_of(found);
                let (ns, samples) = (
                    unit.front_ns(found.1 as usize),
                    unit.nodes[found.1 as usize].3,
                );
                down.add(path.iter(), ns, samples, &unit.unit);
                let of = by_unit.entry(unit.record as u32).or_default();
                *of = (of.0 + ns, of.1 + samples);
            }
            // Units can have what is in the tree without a sample in it.
            for (unit, path) in others.iter().map(path_of) {
                down.mark(path.iter(), &unit.unit);
                by_unit.entry(unit.record as u32).or_default();
            }
            // Its trees' rows are made here, in parallel; their names are
            // told where the template is put, in order, so that the report's
            // strings are numbered the same every time.
            let down = down.rows(instance_limit, limit, true);
            let up = up.rows(limit, limit, false);
            (down, up, by_unit)
        };

        let of_template = self.instances_of(&position);
        let several = self.several_ns();
        let file_ids: HashMap<&str, u32> = self
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.as_str(), i as u32))
            .collect();
        // Some at a time, each put as a part as soon as it is made: all of
        // their trees at once are gigabytes in a large build.
        let mut rows = Vec::new();
        for (at, (&t, list)) in order.iter().zip(&of_template).enumerate() {
            if at % TEMPLATES_AT_A_TIME == 0 {
                let end = (at + TEMPLATES_AT_A_TIME).min(order.len());
                rows = in_parallel(&indexes[at..end], rows_of);
                rows.reverse();
            }
            let (down, up, mut by_unit) = rows.pop().expect("a batch has a row for each template");
            let total = &totals[t as usize];
            c.name.push(strings.id(&self.names[t as usize]));
            for (column, ns) in c.front.iter_mut().zip(total.front) {
                column.push(ns);
            }
            c.own_ns.push(total.own_ns);
            c.samples.push(total.samples);
            c.units.push(total.units.count());
            let of = self.instances_told(list);
            c.instances.push(of.instantiated);
            c.several_ns.push(several[t as usize]);
            let kind = of.kind;
            c.kind.push(kind.unwrap_or(MATCHING) as u8);
            c.file
                .push(strings.opt(of.file.map(|f| self.files[f as usize].as_str())));
            c.line.push(of.line);

            // Units with an instance have it, whatever their trees tell.
            for &i in list {
                for unit in self.instances[i as usize].units.iter() {
                    by_unit.entry(unit).or_default();
                }
            }
            let mut units = UnitTimes::default();
            for (unit, (ns, samples)) in by_unit {
                units.push(unit, (ns, ns, samples));
            }
            let units = units.sorted();

            // Of functions every way is known.
            let functions = kind == Some(0);
            let down = self.instance_tree(down, strings);
            let up = self.template_tree(up, functions, sources, strings);
            let origins = self.template_origins(list, &file_ids, sources, strings);
            let details = TemplateDetails {
                down,
                up,
                units,
                origins,
            };
            emit(at, details);
        }
        c
    }

    /// What is told of a template by its instances: how many there are, what
    /// they are, and where it is defined (where most units have one).
    fn instances_told(&self, list: &[u32]) -> InstancesTold {
        let instances = || list.iter().map(|&i| &self.instances[i as usize]);
        let instantiated = || instances().filter(|i| i.units.count() > 0);
        let place = |i: &&Instance| {
            let file = i.file.map(|f| self.files[f as usize].as_str());
            (std::cmp::Reverse(i.units.count()), file, i.line)
        };
        let instance = instantiated().min_by_key(place);
        let instance = instance.or_else(|| instances().min_by_key(place));
        let kinds = || instances().map(|i| i.key.kind);
        InstancesTold {
            instantiated: instantiated().count() as u32,
            kind: [0, 1, 3].into_iter().find(|&k| kinds().any(|i| i == k)),
            file: instance.and_then(|i| i.file),
            line: instance.map_or(0, |i| i.line),
        }
    }

    /// The templates a report lists, the slowest first.
    fn listed_templates(&self, totals: &[Total], limits: &Limits) -> Vec<u32> {
        let mut order: Vec<u32> = (0..totals.len() as u32)
            .filter(|&t| totals[t as usize].samples >= MIN_SAMPLES)
            .collect();
        order.sort_by_key(|&t| {
            let total = &totals[t as usize];
            (std::cmp::Reverse(total.own_ns), &self.names[t as usize])
        });
        order.truncate(limits.get("templates").keep(order.len()));
        order
    }

    /// The templates a report lists, the slowest first: what `columns` has
    /// of them, without their trees.
    pub fn template_facts(&self, limits: &Limits) -> Vec<TemplateFact> {
        let totals = self.totals();
        let order = self.listed_templates(&totals, limits);
        let mut position: Vec<Option<u32>> = vec![None; totals.len()];
        for (i, &t) in order.iter().enumerate() {
            position[t as usize] = Some(i as u32);
        }
        let of_template = self.instances_of(&position);
        order
            .iter()
            .zip(&of_template)
            .map(|(&t, list)| {
                let total = &totals[t as usize];
                let of = self.instances_told(list);
                TemplateFact {
                    name: self.names[t as usize].clone(),
                    ns: total.front_ns(),
                    own_ns: total.own_ns,
                    samples: total.samples,
                    back_ns: 0,
                    units: total.units.count(),
                    instances: of.instantiated,
                    file: of.file.map(|f| self.files[f as usize].clone()),
                }
            })
            .collect()
    }

    /// Each unit's front end but for preprocessing, by files, given to `emit`
    /// as soon as it is made (none for those without requests, in C say); and
    /// what files, headers and functions have of it.
    #[allow(clippy::too_many_arguments)]
    pub fn unit_front_ends(
        &self,
        records: &[Invocation],
        functions: &Functions,
        limits: &Limits,
        files: Files,
        sources: &mut Sources<'_>,
        strings: &mut Strings,
        // Each unit's front end, by its record, as soon as it is made.
        emit: &mut dyn FnMut(usize, Option<UnitFrontEnd>),
    ) -> (Vec<UnitFiles>, FrontEnds, FunctionsRequests) {
        let Files {
            project,
            pages,
            trees: make_trees,
        } = files;
        let limit = limits.get("front-end");
        let numbered: Vec<usize> = (0..self.units.len()).collect();
        // Of the templates the report lists only.
        let mut listed = vec![false; self.names.len()];
        for t in self.listed_templates(&self.totals(), limits) {
            listed[t as usize] = true;
        }
        let tree_of = |&n: &usize| {
            let unit = &self.units[n];
            let r = &records[unit.record];
            let rows = &functions.rows[unit.record];
            let mut files: Strings = Strings::default();
            let bodies = Bodies::of(r, rows, functions, &mut files);
            let none = Units::default();
            let mut part = Part::default();
            // Optimizing the functions, each where the front end has its body.
            let mut back = Part::default();
            let mut path = Vec::new();
            let mut way = Vec::new();
            // Bodies: those of instances where they are requested, the others
            // where they are defined.
            // What is of the files themselves: the front end's (ns, estimated
            // ns, samples), and optimizing their functions.
            let mut itself: HashMap<u32, (u64, u64, u64)> = HashMap::new();
            let mut back_of: HashMap<u32, u64> = HashMap::new();
            let mut placed: Vec<Option<u32>> = vec![None; r.functions.list.len()];
            let mut placed_line: Vec<Option<i64>> = vec![None; r.functions.list.len()];
            let list: Vec<_> = r.functions.iter().collect();
            let requests = &r.functions.requests;
            // Of each function, the row it is placed by: that of its body, or
            // where it is requested; a copy GCC made of it (.isra, .constprop),
            // which has neither, is where it is.
            let mut main: HashMap<Sid, usize> = HashMap::new();
            for first in [true, false] {
                for (i, (f, row)) in list.iter().zip(rows).enumerate() {
                    let Some(key) = row.key else { continue };
                    let by = match first {
                        true => requests[i] >= 0,
                        false => f.body.is_some(),
                    };
                    if by {
                        main.entry(Sid::from(key)).or_insert(i);
                    }
                }
            }
            for (i, (f, own_row)) in list.iter().zip(rows).enumerate() {
                let body = f.body;
                if body.is_none() && f.passes_ns == 0 {
                    continue;
                }
                let at = own_row
                    .key
                    .and_then(|k| main.get(&Sid::from(k)).copied())
                    .unwrap_or(i);
                let (row, request) = (&rows[at], requests[at]);
                let line = list[at].line;
                path.clear();
                if let Ok(request) = usize::try_from(request) {
                    self.requested_at(unit, request, &mut files, &bodies, &mut way, &mut path);
                } else {
                    // Under the functions it is in, itself among them.
                    let file = row
                        .file
                        .map_or("?", |f| functions.files[f as usize].as_str());
                    let file = files.number(file);
                    path.push(Here::File(file));
                    bodies.path_to(file, line, &mut path);
                    let key = row.key.map_or(-1, Sid::from);
                    match bodies.of_function[at] {
                        Some(own) if path.last() == Some(&Here::Within(Some(own))) => {}
                        Some(own) => path.push(Here::Within(Some(own))),
                        None => path.push(Here::Function(row.name, key)),
                    }
                    // Of an instance, among those of the template.
                    if let Some(own) = bodies.of_function[at]
                        && bodies.rows[own as usize].1 == SEVERAL
                    {
                        path.push(Here::Function(row.name, key));
                    }
                    path.push(Here::Body);
                }
                if let Some(&Here::File(file)) = path.first() {
                    placed[i] = Some(file);
                }
                // The line the instances it is among are under.
                let before = path.iter().take_while(|h| !matches!(h, Here::Instance(_)));
                if path.iter().any(|h| matches!(h, Here::Instance(_))) {
                    placed_line[i] = before
                        .filter_map(|h| {
                            if let Here::Line(l) = h {
                                Some(*l)
                            } else {
                                None
                            }
                        })
                        .last();
                }
                if let Some(file) = of_file_itself(&path) {
                    *back_of.entry(file).or_default() += f.passes_ns;
                    if let Some(body) = body {
                        itself.entry(file).or_default().0 += body.self_ns;
                    }
                }
                if let Some(body) = body {
                    part.add(path.iter(), body.self_ns, 0, &none);
                }
                if f.passes_ns > 0 {
                    back.add(path.iter(), f.passes_ns, 0, &none);
                }
            }
            // The rest, as the samples outside of bodies tell.
            let rest = rest_ns(r);
            let sampled: u64 = unit.nodes.iter().map(|n| n.4).sum();
            if sampled == 0 {
                part.add([Here::Undivided].iter(), rest, 0, &none);
            }
            let scale = rest as f64 / sampled.max(1) as f64;
            for (n, node) in unit.nodes.iter().enumerate() {
                if node.5 == 0 {
                    continue;
                }
                path.clear();
                self.requested_at(unit, n, &mut files, &bodies, &mut way, &mut path);
                if path.len() == 1 {
                    path.push(Here::Declarations);
                }
                let ns = (node.4 as f64 * scale) as u64;
                if let Some(file) = of_file_itself(&path) {
                    let t = itself.entry(file).or_default();
                    t.0 += ns;
                    t.1 += ns;
                    t.2 += node.5;
                }
                part.add(path.iter(), ns, node.5, &none);
            }
            // What the unit's own tree, the functions' and all units' need of
            // it, so that units' whole trees are not kept together.
            let mut of_functions: HashMap<Sid, UnitRequestsOf> = HashMap::new();
            for (f, row) in r.functions.iter().zip(rows) {
                if let (Some(body), Some(key)) = (f.body, row.key) {
                    of_functions.entry(Sid::from(key)).or_default().body_ns += body.self_ns;
                }
            }
            self.functions_in(&part, &bodies.rows, -1, false, &mut of_functions);
            self.functions_in(&back, &bodies.rows, -1, true, &mut of_functions);
            let mut of_files: Vec<FileFrontEnd> = itself
                .into_iter()
                .map(|(f, (ns, estimated_ns, samples))| FileFrontEnd {
                    path: files.table[f as usize].clone(),
                    ns,
                    estimated_ns,
                    samples,
                    back_ns: back_of.remove(&f).unwrap_or(0),
                })
                .collect();
            // Files with no front end's time of their own but optimization.
            of_files.extend(back_of.into_iter().map(|(f, back_ns)| FileFrontEnd {
                path: files.table[f as usize].clone(),
                ns: 0,
                estimated_ns: 0,
                samples: 0,
                back_ns,
            }));
            // One copy of each path for all its functions.
            let paths: Vec<invocation::Name> = files
                .table
                .iter()
                .map(|p| invocation::Name::of(p))
                .collect();
            let of_files = UnitFiles {
                files: of_files,
                placed: placed
                    .iter()
                    .map(|f| f.map(|f| paths[f as usize].clone()))
                    .collect(),
                placed_line,
            };
            let lines = request_lines(&part, &back);
            let mut of_templates: HashMap<u32, [Part<Here>; 2]> = HashMap::new();
            for (n, tree) in [&part, &back].into_iter().enumerate() {
                self.templates_in(tree, &mut Vec::new(), n, &listed, &mut of_templates);
            }
            let trees = match make_trees {
                false => [(Part::default(), Vec::new()), (Part::default(), Vec::new())],
                true => [part, back].map(|mut part| {
                    let shallow = part.pruned(MERGED_DEPTH);
                    together_from_outside(&mut part, &files.table, project);
                    (shallow, part.rows(limit, limit, false))
                }),
            };
            (
                n,
                rest,
                files.table,
                trees,
                bodies.rows,
                of_files,
                of_functions,
                lines,
                of_templates,
            )
        };
        let mut by_file = vec![UnitFiles::default(); records.len()];
        // All units' together, by the files and functions of all.
        let mut all = Part::default();
        let mut all_back = Part::default();
        let mut all_files = Strings::default();
        let mut all_within: Vec<(u32, Sid, i64, u32)> = Vec::new();
        let mut within_index: HashMap<(u32, Sid, i64, u32), u32> = HashMap::new();
        let mut all_rest = 0;
        let mut all_lines: HashMap<(String, i64), LineTotal> = HashMap::new();
        let mut all_templates: HashMap<u32, [Part<Here>; 2]> = HashMap::new();
        let mut by_function: HashMap<Sid, Requests> = HashMap::new();
        // In batches, so that what units' trees need is not all kept at once.
        for batch in numbered.chunks(BATCH) {
            let trees = in_parallel(batch, tree_of);
            for (
                n,
                rest,
                files,
                [(part, rows), (back, back_rows)],
                within,
                of_files,
                of_functions,
                lines,
                of_templates,
            ) in trees
            {
                let unit = &self.units[n];
                for (t, trees) in of_templates {
                    let all = all_templates.entry(t).or_default();
                    for (all, tree) in all.iter_mut().zip(&trees) {
                        all.merge(tree, &|h| h, &unit.unit);
                    }
                }
                // What each line requests, over all units.
                for ((file, line), of) in lines {
                    let UnitLine {
                        times,
                        around,
                        front,
                        back,
                    } = of;
                    let path = &files[file as usize];
                    if path == "?" {
                        continue;
                    }
                    let function = around.map(|w| match within[w as usize] {
                        (name, SEVERAL, _, _) => functions.group_names[name as usize].as_str(),
                        (name, _, _, _) => functions.names[name as usize].as_str(),
                    });
                    let all = all_lines.entry((path.clone(), line)).or_default();
                    all.add(&times);
                    all.units += 1;
                    all.front.merge(&front, &|h| h, &unit.unit);
                    all.back.merge(&back, &|h| h, &unit.unit);
                    if all.function.is_none() {
                        all.function = function.map(str::to_owned);
                    }
                }
                by_file[unit.record] = of_files;
                all_rest += rest;
                for (key, of) in of_functions {
                    let all = by_function.entry(key).or_default();
                    let (ns, estimated_ns, samples) = requested(&of.tree).unwrap_or_default();
                    all.by_unit
                        .push(unit.record as u32, (of.body_ns + ns, estimated_ns, samples));
                    all.tree.merge(&of.tree, &|here| here, &unit.unit);
                    all.back.merge(&of.back, &|here| here, &unit.unit);
                    for (instance, line) in of.lines {
                        let units: &mut HashMap<i64, Units> =
                            all.lines.entry(instance).or_default();
                        units.entry(line).or_default().add(&unit.unit);
                    }
                    if let Some(f) = of.file {
                        all.file.get_or_insert_with(|| files[f as usize].clone());
                    }
                }
                if !make_trees {
                    continue;
                }
                let of_files: Vec<u32> = files.iter().map(|f| all_files.number(f)).collect();
                let of_within: Vec<u32> = within
                    .iter()
                    .map(|&(name, key, line, file)| {
                        let at = (name, key, line, of_files[file as usize]);
                        *within_index.entry(at).or_insert_with(|| {
                            all_within.push(at);
                            all_within.len() as u32 - 1
                        })
                    })
                    .collect();
                let map = |here| match here {
                    Here::File(f) => Here::File(of_files[f as usize]),
                    Here::Within(Some(f)) => Here::Within(Some(of_within[f as usize])),
                    other => other,
                };
                all.merge(&part, &map, &unit.unit);
                all_back.merge(&back, &map, &unit.unit);
                let tree = Tree {
                    rest_ns: rest,
                    rows,
                    back: back_rows,
                    files: &files,
                    within: &within,
                    units: false,
                };
                // Each unit's is a part, put as soon as it is made.
                let front = self.front_end_columns(tree, functions, sources, strings);
                emit(unit.record, Some(front));
            }
        }
        // A unit that is not told by files has none, which its page reads too.
        let told: std::collections::HashSet<usize> = self.units.iter().map(|u| u.record).collect();
        for record in (0..records.len()).filter(|r| !told.contains(r)) {
            emit(record, None);
            // Its optimization by the files the functions are defined in, as
            // its front end is not told by files.
            if !make_trees {
                continue;
            }
            let units = Units::one(record as u32);
            for (f, row) in records[record]
                .functions
                .iter()
                .zip(&functions.rows[record])
            {
                if f.passes_ns == 0 {
                    continue;
                }
                let file = row
                    .file
                    .map_or("?", |f| functions.files[f as usize].as_str());
                let path = [
                    Here::File(all_files.number(file)),
                    Here::Function(row.name, row.key.map_or(-1, Sid::from)),
                ];
                all_back.add(path.iter(), f.passes_ns, 0, &units);
            }
        }
        // Each header's, then all of it.
        let mut headers = Vec::new();
        let empty = Part::default();
        let mut with_files: Vec<u32> = all
            .children
            .keys()
            .chain(all_back.children.keys())
            .filter_map(|h| match h {
                Here::File(f) => Some(*f),
                _ => None,
            })
            .collect();
        with_files.sort_unstable();
        with_files.dedup();
        for f in with_files {
            let path = &all_files.table[f as usize];
            if !pages.contains(path.as_str()) {
                continue;
            }
            let name = strings.id(path);
            let of = |p: &Part<Here>| {
                p.children
                    .get(&Here::File(f))
                    .unwrap_or(&empty)
                    .rows(limit, limit, false)
            };
            let tree = Tree {
                rest_ns: 0,
                rows: of(&all),
                back: of(&all_back),
                files: &all_files.table,
                within: &all_within,
                units: true,
            };
            headers.push((
                name,
                self.front_end_columns(tree, functions, sources, strings),
            ));
        }
        headers.sort_by_key(|h| h.0);
        together_from_outside(&mut all, &all_files.table, project);
        together_from_outside(&mut all_back, &all_files.table, project);
        let tree = Tree {
            rest_ns: all_rest,
            rows: all.rows(limit, limit, false),
            back: all_back.rows(limit, limit, false),
            files: &all_files.table,
            within: &all_within,
            units: true,
        };
        let all = self.front_end_columns(tree, functions, sources, strings);
        let (lines, line_trees) = self.request_line_columns(all_lines, limit, sources, strings);
        let template_requests = self.template_request_columns(all_templates, limit, strings);
        let fronts = FrontEnds {
            all,
            lines,
            line_trees,
            template_requests,
            of_files: HeaderTrees {
                files: headers.iter().map(|h| h.0).collect(),
                trees: headers.into_iter().map(|h| h.1).collect(),
            },
        };
        (by_file, fronts, FunctionsRequests(by_function))
    }

    /// Of the functions of `keys`: the front end's time for each in each unit,
    /// and what those that request any request; in FUNCTION_CHUNKS parts.
    pub fn function_requests(
        &self,
        of: FunctionsRequests,
        keys: &std::collections::HashSet<Sid>,
        limits: &Limits,
        sources: &mut Sources<'_>,
        strings: &mut Strings,
    ) -> (Vec<FunctionRequestChunk>, RequestedTotals) {
        let limit = limits.get("front-end");
        let mut chunks: Vec<FunctionRequestChunk> = (0..FUNCTION_CHUNKS)
            .map(|_| FunctionRequestChunk::default())
            .collect();
        let mut totals = RequestedTotals::default();
        let mut list: Vec<_> =
            of.0.into_iter()
                .filter(|(key, _)| keys.contains(key))
                .collect();
        list.sort_by_key(|(key, _)| *key);
        for (key, requests) in list {
            let requested = requested(&requests.tree);
            if let Some((ns, estimated_ns, samples)) = requested {
                totals.key.push(key);
                totals.ns.push(ns);
                totals.estimated_ns.push(estimated_ns);
                totals.samples.push(samples);
            }
            // What it requests, of the front end and of optimization.
            let ns = requested.map_or(0, |r| r.0)
                + crate::requests::requested(&requests.back).map_or(0, |r| r.0);
            let mut c = TreeColumns::default();
            let mut other_lines = Vec::new();
            let rows_of = |tree: &Part<Here>| match ns < SMALL_REQUESTS {
                true => Vec::new(),
                false => tree.rows(limit, limit, false),
            };
            let back = self.request_columns(rows_of(&requests.back), strings);
            for row in rows_of(&requests.tree) {
                let (what, name, key) = self.request_item(&row, strings);
                c.push(&row, what, name, key, Some(row.units));
                let mut others = 0;
                // The line that requests it first in most units.
                if let (Some(0), Some(Here::Instance(i))) = (row.parent, row.item)
                    && let Some(lines) = requests.lines.get(&i)
                {
                    let most = lines
                        .iter()
                        .max_by_key(|(line, units)| (units.count(), std::cmp::Reverse(**line)));
                    if let Some((&line, _)) = most {
                        *c.line.last_mut().unwrap() = line;
                        let text = requests.file.as_deref().and_then(|f| sources.line(f, line));
                        *c.text.last_mut().unwrap() = text.map_or(-1, |t| strings.id(&t));
                    }
                    others = lines.len() as u32 - 1;
                }
                other_lines.push(others);
            }
            let chunk = &mut chunks[key as usize % FUNCTION_CHUNKS];
            chunk.key.push(key);
            chunk.requests.push(FunctionRequests {
                tree: c,
                back,
                other_lines,
                units: requests.by_unit.sorted(),
            });
        }
        // Where each is requested from.
        let file_ids: HashMap<&str, u32> = self
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.as_str(), i as u32))
            .collect();
        let mut origins: Vec<_> = self
            .origins
            .iter()
            .filter(|(key, _)| keys.contains(&Sid::from(**key)))
            .collect();
        origins.sort_unstable_by_key(|(key, _)| **key);
        for (&key, places) in origins {
            let key = Sid::from(key);
            let mut list: Vec<(&u32, &Units)> = places.iter().collect();
            list.sort_by_key(|(place, units)| (std::cmp::Reverse(units.count()), **place));
            let mut rows = OriginRows::default();
            for (&place, units) in list {
                let (place, text, function) = self.place_told(place, &file_ids, sources, strings);
                rows.place.push(place);
                rows.text.push(text);
                rows.function.push(function);
                let units: Vec<u32> = units.iter().collect();
                rows.ns.push(
                    units
                        .iter()
                        .map(|&u| self.time_in.get(&(key as u32, u)).copied().unwrap_or(0))
                        .collect(),
                );
                rows.units.push(units);
            }
            let chunk = &mut chunks[key as usize % FUNCTION_CHUNKS];
            chunk.origin_key.push(key);
            chunk.origins.push(rows);
        }
        (chunks, totals)
    }

    /// A place as a page tells it, of the strings: "file:line" (or -1 where
    /// GCC tells no file), what is written there and the function around it
    /// (or -1).
    fn place_told(
        &self,
        place: u32,
        file_ids: &HashMap<&str, u32>,
        sources: &mut Sources<'_>,
        strings: &mut Strings,
    ) -> (i64, i64, i64) {
        let place = &self.places[place as usize];
        let (file, line) = place
            .rsplit_once(':')
            .map_or((place.as_str(), 0), |(f, l)| (f, l.parse().unwrap_or(0)));
        if file == "?" {
            return (-1, -1, -1);
        }
        let text = sources.line(file, line).map_or(-1, |t| strings.id(&t));
        let around = file_ids
            .get(file)
            .and_then(|f| self.bodies.get(f))
            .and_then(|list| {
                list.iter()
                    .filter(|&&(first, last, _)| first <= line && line <= last)
                    .min_by_key(|&&(first, last, _)| last - first)
            });
        let function = around.map_or(-1, |&(_, _, name)| {
            strings.id(&self.instance_names.functions[name as usize])
        });
        (strings.id(place), text, function)
    }

    /// Where a template's instances that are functions are requested from
    /// first, by place: what the units it is the place of take for them, and
    /// for each of them. The most first, as far as PLACES.
    fn template_origins(
        &self,
        list: &[u32],
        file_ids: &HashMap<&str, u32>,
        sources: &mut Sources<'_>,
        strings: &mut Strings,
    ) -> TemplateOrigins {
        // By place: the units, and by function the units with the time in each.
        type ByUnit = Vec<(u32, u64)>;
        // A place: its units, its functions with their time and its units', and its time.
        type Place = (u32, Units, Vec<(u32, u64, ByUnit)>, u64);
        let mut by_place: HashMap<u32, (Units, HashMap<u32, ByUnit>)> = HashMap::new();
        for &i in list {
            for &key in &self.instances[i as usize].keys {
                let Some(places) = self.origins.get(&key) else {
                    continue;
                };
                for (&place, units) in places {
                    let (all, fns) = by_place.entry(place).or_default();
                    all.add(units);
                    let of = fns.entry(key).or_default();
                    of.extend(
                        units
                            .iter()
                            .map(|u| (u, self.time_in.get(&(key, u)).copied().unwrap_or(0))),
                    );
                }
            }
        }
        let mut places: Vec<Place> = by_place
            .into_iter()
            .map(|(place, (units, fns))| {
                let mut fns: Vec<(u32, u64, ByUnit)> = fns
                    .into_iter()
                    .map(|(key, mut by_unit)| {
                        by_unit.sort_by_key(|&(u, ns)| (std::cmp::Reverse(ns), u));
                        (key, by_unit.iter().map(|b| b.1).sum(), by_unit)
                    })
                    .collect();
                fns.sort_by_key(|f| (std::cmp::Reverse(f.1), f.0));
                let ns = fns.iter().map(|f| f.1).sum();
                (place, units, fns, ns)
            })
            .collect();
        places.sort_by_key(|p| (std::cmp::Reverse(p.3), p.0));
        let mut c = TemplateOrigins {
            others: places.len().saturating_sub(PLACES) as u32,
            others_ns: places.iter().skip(PLACES).map(|p| p.3).sum(),
            ..Default::default()
        };
        for (place, units, fns, ns) in places.into_iter().take(PLACES) {
            let (place, text, function) = self.place_told(place, file_ids, sources, strings);
            c.place.push(place);
            c.text.push(text);
            c.function.push(function);
            c.ns.push(ns);
            c.units.push(units.count());
            c.functions
                .push(fns.iter().map(|f| Sid::from(f.0)).collect());
            c.function_ns.push(fns.iter().map(|f| f.1).collect());
            c.function_units.push(
                fns.iter()
                    .map(|f| f.2.iter().map(|b| b.0).collect())
                    .collect(),
            );
            c.function_unit_ns.push(
                fns.iter()
                    .map(|f| f.2.iter().map(|b| b.1).collect())
                    .collect(),
            );
        }
        c
    }

    /// The functions in a tree of a unit's front end with what they request:
    /// of one whose lines are known, its body and the instances its lines
    /// request (and from which line); of an instance, what it requests.
    /// `above` is the number of the instance the part is of, or -1: an
    /// instance of the same function in it (its declaration, then its
    /// definition, say) is that function.
    fn functions_in(
        &self,
        part: &Part<Here>,
        within: &[(u32, Sid, i64, u32)],
        above: Sid,
        back: bool,
        out: &mut HashMap<Sid, UnitRequestsOf>,
    ) {
        for (here, child) in &part.children {
            match *here {
                Here::Within(Some(f)) if within[f as usize].1 >= 0 => {
                    let (_, key, _, file) = within[f as usize];
                    let of = out.entry(key).or_default();
                    of.file = Some(file);
                    for (inner, part) in &child.children {
                        match *inner {
                            Here::Body => {
                                let tree = if back { &mut of.back } else { &mut of.tree };
                                tree.adopt(Here::Body, part, 0);
                                tree.add_time(part.ns, part.estimated_ns, part.samples);
                            }
                            Here::Line(line) => {
                                // A function in the line is apart.
                                let (mut ns, mut estimated_ns, mut samples) =
                                    (part.ns, part.estimated_ns, part.samples);
                                for (h, p) in &part.children {
                                    match *h {
                                        Here::Instance(i) => {
                                            let tree =
                                                if back { &mut of.back } else { &mut of.tree };
                                            tree.adopt(*h, p, FUNCTION_REQUESTS_DEPTH - 1);
                                            if !back {
                                                of.lines.push((i, line));
                                            }
                                        }
                                        _ => {
                                            ns = ns.saturating_sub(p.ns);
                                            estimated_ns =
                                                estimated_ns.saturating_sub(p.estimated_ns);
                                            samples = samples.saturating_sub(p.samples);
                                        }
                                    }
                                }
                                let tree = if back { &mut of.back } else { &mut of.tree };
                                tree.add_time(ns, estimated_ns, samples);
                            }
                            _ => {}
                        }
                    }
                }
                Here::Function(_, key) if key >= 0 => {
                    if let Some(body) = child.children.get(&Here::Body) {
                        let of = out.entry(key).or_default();
                        let tree = if back { &mut of.back } else { &mut of.tree };
                        tree.adopt(Here::Body, body, 0);
                        tree.add_time(body.ns, body.estimated_ns, body.samples);
                    }
                }
                Here::Instance(i) if ![-1, above].contains(&self.instances[i as usize].key()) => {
                    let key = self.instances[i as usize].key();
                    let of = out.entry(key).or_default();
                    let tree = if back { &mut of.back } else { &mut of.tree };
                    self.adopt_requests(tree, child, key);
                    tree.add_time(child.ns, child.estimated_ns, child.samples);
                }
                _ => {}
            }
            let above = match *here {
                Here::Instance(i) => self.instances[i as usize].key(),
                _ => -1,
            };
            self.functions_in(child, within, above, back, out);
        }
    }

    /// What a row of what a function requests is.
    fn request_item(&self, row: &Row<Here>, strings: &mut Strings) -> (u8, Sid, Sid) {
        match row.item {
            Some(Here::Body) => (BODY, -1, -1),
            Some(Here::Instance(i)) => {
                let instance = &self.instances[i as usize];
                (
                    INSTANCE,
                    strings.id(self.instance_names.of(instance.key.name)),
                    instance.key(),
                )
            }
            _ => {
                let (what, name) = unnamed(row);
                (what, name, -1)
            }
        }
    }

    /// The columns of what a function requests.
    fn request_columns(&self, rows: Vec<Row<Here>>, strings: &mut Strings) -> TreeColumns {
        let mut c = TreeColumns::default();
        for row in rows {
            let (what, name, key) = self.request_item(&row, strings);
            c.push(&row, what, name, key, Some(row.units));
        }
        c
    }

    /// What the instances of each template in a unit's tree (its front end's,
    /// 0, or its optimization's, 1) request, from their outermost: as
    /// children of the template's tree.
    fn templates_in(
        &self,
        part: &Part<Here>,
        above: &mut Vec<u32>,
        which: usize,
        listed: &[bool],
        out: &mut HashMap<u32, [Part<Here>; 2]>,
    ) {
        for (here, child) in &part.children {
            let Here::Instance(i) = *here else {
                self.templates_in(child, above, which, listed, out);
                continue;
            };
            let t = self.instances[i as usize].template;
            if listed[t as usize] && !above.contains(&t) {
                let tree = &mut out.entry(t).or_default()[which];
                self.adopt_template(tree, child, t);
            }
            above.push(t);
            self.templates_in(child, above, which, listed, out);
            above.pop();
        }
    }

    /// What an instance of template `t` requests, as children of `tree`; an
    /// instance of the same template in it is it.
    fn adopt_template(&self, tree: &mut Part<Here>, part: &Part<Here>, t: u32) {
        for (h, p) in &part.children {
            match *h {
                Here::Instance(j) if self.instances[j as usize].template == t => {
                    self.adopt_template(tree, p, t)
                }
                Here::Instance(_) => {
                    tree.adopt(*h, p, FUNCTION_REQUESTS_DEPTH - 1);
                    tree.add_time(p.ns, p.estimated_ns, p.samples);
                }
                _ => {}
            }
        }
    }

    /// What templates' instances request, as columns, in TEMPLATE_CHUNKS parts.
    fn template_request_columns(
        &self,
        templates: HashMap<u32, [Part<Here>; 2]>,
        limit: Limit,
        strings: &mut Strings,
    ) -> Vec<TemplateRequestChunk> {
        let mut chunks: Vec<TemplateRequestChunk> = (0..TEMPLATE_CHUNKS)
            .map(|_| TemplateRequestChunk::default())
            .collect();
        let mut list: Vec<_> = templates
            .into_iter()
            .filter(|(_, [front, back])| front.ns + back.ns >= SMALL_REQUESTS)
            .collect();
        list.sort_by_key(|(t, _)| *t);
        for (t, [front, back]) in list {
            let name = strings.id(&self.names[t as usize]);
            let chunk = &mut chunks[name as usize % TEMPLATE_CHUNKS];
            chunk.name.push(name);
            chunk
                .front
                .push(self.request_columns(front.rows(limit, limit, false), strings));
            chunk
                .back
                .push(self.request_columns(back.rows(limit, limit, false), strings));
        }
        chunks
    }

    /// What an instance of function `key` requests, as children of `tree`;
    /// an instance of the same function in it is it.
    fn adopt_requests(&self, tree: &mut Part<Here>, part: &Part<Here>, key: Sid) {
        for (h, p) in &part.children {
            match *h {
                Here::Instance(j) if self.instances[j as usize].key() == key => {
                    self.adopt_requests(tree, p, key)
                }
                _ => tree.adopt(*h, p, FUNCTION_REQUESTS_DEPTH - 1),
            }
        }
    }

    /// The columns of a tree of front end, with the text of its lines.
    fn front_end_columns(
        &self,
        tree: Tree,
        functions: &Functions,
        sources: &mut Sources<'_>,
        strings: &mut Strings,
    ) -> UnitFrontEnd {
        let Tree {
            rest_ns,
            rows,
            back,
            files,
            within,
            units,
        } = tree;
        let mut columns = |rows: Vec<Row<Here>>| {
            let mut c = TreeColumns::default();
            // The file each row is of.
            let mut file_at: Vec<Option<u32>> = Vec::with_capacity(rows.len());
            for row in rows {
                let (what, name, key, line) = match row.item {
                    Some(Here::File(file)) => (FILE, strings.id(&files[file as usize]), -1, 0),
                    Some(Here::Body) => (BODY, -1, -1, 0),
                    Some(Here::Function(name, key)) => (
                        FUNCTION,
                        strings.id(&functions.names[name as usize]),
                        key,
                        0,
                    ),
                    Some(Here::Declarations) => (DECLARATIONS, -1, -1, 0),
                    Some(Here::Within(Some(f))) => match within[f as usize] {
                        (name, SEVERAL, line, _) => (
                            WITHIN,
                            strings.id(&functions.group_names[name as usize]),
                            -1,
                            line,
                        ),
                        (name, key, line, _) => (
                            WITHIN,
                            strings.id(&functions.names[name as usize]),
                            key,
                            line,
                        ),
                    },
                    Some(Here::Within(None)) => (WITHIN, -1, -1, 0),
                    Some(Here::Line(line)) => (LINE, -1, -1, line),
                    Some(Here::Instance(i)) => {
                        let instance = &self.instances[i as usize];
                        let name = strings.id(self.instance_names.of(instance.key.name));
                        (INSTANCE, name, instance.key(), 0)
                    }
                    Some(Here::Undivided) => (UNDIVIDED, -1, -1, 0),
                    Some(Here::Outside) => (OUTSIDE, -1, -1, 0),
                    Some(Here::Nowhere) => (FILE, strings.id("?"), -1, 0),
                    None => {
                        let (what, name) = unnamed(&row);
                        (what, name, -1, 0)
                    }
                };
                let file = match row.item {
                    Some(Here::File(file)) => Some(file),
                    Some(Here::Within(Some(f))) => Some(within[f as usize].3),
                    _ => row.parent.and_then(|p| file_at[p]),
                };
                file_at.push(file);
                // A line has its text, as the file is now.
                let text = match (row.item, file) {
                    (Some(Here::Line(line)), Some(file)) => sources
                        .line(&files[file as usize], line)
                        .map(|t| strings.id(&t)),
                    _ => None,
                };
                c.push(&row, what, name, key, units.then_some(row.units));
                *c.text.last_mut().unwrap() = text.unwrap_or(-1);
                *c.line.last_mut().unwrap() = line;
            }
            c
        };
        let tree = columns(rows);
        let back = columns(back);
        UnitFrontEnd {
            rest_ns,
            tree,
            back,
        }
    }

    /// The lines that request instances, the largest first, as columns.
    fn request_line_columns(
        &self,
        lines: HashMap<(String, i64), LineTotal>,
        limit: Limit,
        sources: &mut Sources<'_>,
        strings: &mut Strings,
    ) -> (RequestLines, Vec<LineTrees>) {
        let mut list: Vec<_> = lines
            .into_iter()
            .filter(|(_, t)| t.front_ns + t.back_ns > 0)
            .collect();
        list.sort_by(|a, b| {
            (b.1.front_ns + b.1.back_ns)
                .cmp(&(a.1.front_ns + a.1.back_ns))
                .then_with(|| a.0.cmp(&b.0))
        });
        let mut c = RequestLines::default();
        let mut trees: Vec<LineTrees> = Vec::new();
        for (n, ((path, line), t)) in list.into_iter().enumerate() {
            if n % LINE_CHUNK == 0 {
                trees.push(LineTrees::default());
            }
            let chunk = trees.last_mut().unwrap();
            chunk
                .front
                .push(self.instance_columns(t.front.rows(limit, limit, false), strings));
            chunk
                .back
                .push(self.instance_columns(t.back.rows(limit, limit, false), strings));
            c.file.push(strings.id(&path));
            c.line.push(line);
            c.function.push(strings.opt(t.function.as_deref()));
            c.text
                .push(sources.line(&path, line).map_or(-1, |t| strings.id(&t)));
            c.front_ns.push(t.front_ns);
            c.estimated_ns.push(t.estimated_ns);
            c.samples.push(t.samples);
            c.back_ns.push(t.back_ns);
            c.units.push(t.units);
        }
        (c, trees)
    }

    /// A tree of instances, as columns.
    fn instance_columns(&self, rows: Vec<Row<Here>>, strings: &mut Strings) -> TreeColumns {
        let mut c = TreeColumns::default();
        for row in rows {
            let (what, name, key) = match row.item {
                Some(Here::Instance(i)) => {
                    let instance = &self.instances[i as usize];
                    let name = strings.id(self.instance_names.of(instance.key.name));
                    (INSTANCE, name, instance.key())
                }
                None => {
                    let (what, name) = unnamed(&row);
                    (what, name, -1)
                }
                // Not below a line.
                Some(_) => (UNDIVIDED, -1, -1),
            };
            c.push(&row, what, name, key, Some(row.units));
        }
        c
    }

    /// Where a node of a unit's requests is: the file and line its way starts
    /// at, and the instances on it from the outside in; or a file alone, of a
    /// sample without a way.
    fn requested_at(
        &self,
        unit: &UnitRequests,
        node: usize,
        files: &mut Strings,
        bodies: &Bodies,
        way: &mut Vec<Of>,
        path: &mut Vec<Here>,
    ) {
        let root = self.root_item(unit, node);
        let (file, line) = unit.places[root].unwrap_or((None, 0));
        let file = files.number(file.map_or("?", |f| self.files[f as usize].as_str()));
        path.push(Here::File(file));
        unit.way_up(node, way);
        way.dedup();
        if way.iter().any(|of| matches!(of, Of::Instance(_))) {
            bodies.path_to(file, line, path);
            path.push(Here::Line(line));
            path.extend(way.iter().rev().filter_map(|of| match of {
                Of::Instance(i) => Some(Here::Instance(*i)),
                Of::Place(_) => None,
            }));
        }
    }

    /// The item at the top of a node's way.
    fn root_item(&self, unit: &UnitRequests, node: usize) -> usize {
        let mut at = node;
        while let Ok(parent) = usize::try_from(unit.nodes[at].0) {
            at = parent;
        }
        unit.nodes[at].1
    }

    /// Where functions came to be processed.
    fn is_matching(&self, instance: u32) -> bool {
        self.instances[instance as usize].key.kind == MATCHING
    }

    /// The instances of each template that is kept, by time.
    fn instances_of(&self, position: &[Option<u32>]) -> Vec<Vec<u32>> {
        let mut lists = vec![Vec::new(); position.iter().flatten().count()];
        for (i, instance) in self.instances.iter().enumerate() {
            if let Some(p) = position[instance.template as usize] {
                lists[p as usize].push(i as u32);
            }
        }
        for list in &mut lists {
            list.sort_by_key(|&i| {
                let instance = &self.instances[i as usize];
                (std::cmp::Reverse(instance.front_ns), i)
            });
        }
        lists
    }

    /// The nodes that are a template or below it, as (unit, node), for each
    /// template that is kept: those with samples, and the others.
    fn nodes_below(&self, position: &[Option<u32>]) -> Vec<(Found, Found)> {
        let mut lists = vec![Default::default(); position.iter().flatten().count()];
        let mut way = Vec::new();
        let mut seen: Vec<u32> = Vec::new();
        for (u, unit) in self.units.iter().enumerate() {
            for (n, node) in unit.nodes.iter().enumerate() {
                unit.way_up(n, &mut way);
                seen.clear();
                for &of in &way {
                    let Of::Instance(i) = of else { continue };
                    let template = self.instances[i as usize].template;
                    if let Some(p) = position[template as usize].filter(|p| !seen.contains(p)) {
                        seen.push(p);
                        let (sampled, others): &mut (Found, Found) = &mut lists[p as usize];
                        let list = if node.3 > 0 { sampled } else { others };
                        list.push((u as u32, n as u32));
                    }
                }
            }
        }
        lists
    }

    /// Where on the way (itself first) a template is: at its outermost instance,
    /// or when it is only matched, at the outermost match.
    fn outermost(&self, way: &[Of], template: u32) -> Option<(usize, u32)> {
        let of_template = |matching| {
            way.iter().enumerate().rev().find_map(|(at, of)| match of {
                Of::Instance(i) => {
                    let instance = &self.instances[*i as usize];
                    let wanted = instance.template == template && self.is_matching(*i) == matching;
                    wanted.then_some((at, *i))
                }
                Of::Place(_) => None,
            })
        };
        of_template(false).or_else(|| of_template(true))
    }

    /// From a template's instance down to a sampled node.
    fn path_below(&self, unit: &UnitRequests, node: usize, template: u32) -> Vec<Step> {
        let mut way = Vec::new();
        unit.way_up(node, &mut way);
        way.dedup();
        let Some((at, outermost)) = self.outermost(&way, template) else {
            return Vec::new();
        };
        let mut path = Vec::new();
        if self.is_matching(outermost) {
            path.push(Step::Matches);
        }
        path.extend(way[..=at].iter().rev().filter_map(|of| match of {
            Of::Instance(i) => Some(Step::Instance(*i)),
            Of::Place(_) => None,
        }));
        path
    }

    /// The part of each template's time at its instances that several units
    /// have, with what is below those.
    fn several_ns(&self) -> Vec<u64> {
        let mut several = vec![0; self.names.len()];
        let mut way = Vec::new();
        let mut seen: Vec<u32> = Vec::new();
        for unit in &self.units {
            for (n, node) in unit.nodes.iter().enumerate() {
                if node.3 == 0 {
                    continue;
                }
                unit.way_up(n, &mut way);
                seen.clear();
                for &of in &way {
                    let Of::Instance(i) = of else { continue };
                    let template = self.instances[i as usize].template;
                    if seen.contains(&template) {
                        continue;
                    }
                    seen.push(template);
                    let outermost = self.outermost(&way, template);
                    let several_units =
                        |(_, i): (usize, u32)| self.instances[i as usize].units.count() > 1;
                    if outermost.is_some_and(several_units) {
                        several[template as usize] += unit.front_ns(n);
                    }
                }
            }
        }
        several
    }

    fn instance_tree(&self, rows: Vec<Row<Step>>, strings: &mut Strings) -> TreeColumns {
        let mut c = TreeColumns::default();
        for row in rows {
            let (what, name, key, units) = match row.item {
                Some(Step::Instance(i)) => {
                    let instance = &self.instances[i as usize];
                    let name = strings.id(self.instance_names.of(instance.key.name));
                    // Of functions every way is known, of others only whether
                    // they are there at all.
                    let units = match (instance.key.kind, row.parent) {
                        (0, _) => Some(row.units),
                        (MATCHING, _) => None,
                        (_, Some(0)) => Some(instance.units.count()),
                        _ => None,
                    };
                    (INSTANCE, name, instance.key(), units)
                }
                Some(Step::Matches) => (MATCHES, -1, -1, None),
                None => {
                    let (what, name) = unnamed(&row);
                    (what, name, -1, None)
                }
            };
            c.push(&row, what, name, key, units);
        }
        c
    }

    fn template_tree(
        &self,
        rows: Vec<Row<Item>>,
        functions: bool,
        sources: &mut Sources<'_>,
        strings: &mut Strings,
    ) -> TreeColumns {
        let mut c = TreeColumns::default();
        for row in rows {
            let (what, name) = match row.item {
                Some(Item::Template(n)) => (INSTANCE, strings.id(&self.names[n as usize])),
                Some(Item::Place(n)) => (PLACE, strings.id(&self.places[n as usize])),
                None => unnamed(&row),
            };
            c.push(&row, what, name, -1, functions.then_some(row.units));
            // A place has what is written there.
            if let Some(Item::Place(n)) = row.item {
                let text = self.places[n as usize]
                    .rsplit_once(':')
                    .and_then(|(path, line)| sources.line(path, line.parse().ok()?));
                *c.text.last_mut().unwrap() = text.map_or(-1, |t| strings.id(&t));
            }
        }
        c
    }
}

/// The root, or what is left out.
fn unnamed<T>(row: &Row<T>) -> (u8, Sid) {
    match row.left_out {
        0 => (INSTANCE, -1),
        n => (LEFT_OUT, n as Sid),
    }
}

impl TreeColumns {
    fn push<T>(&mut self, row: &Row<T>, what: u8, name: Sid, key: Sid, units: Option<u32>) {
        self.parent.push(row.parent.map_or(-1, |p| p as i64));
        self.what.push(what);
        self.name.push(name);
        self.key.push(key);
        self.line.push(0);
        self.text.push(-1);
        self.ns.push(row.ns);
        self.estimated_ns.push(row.estimated_ns);
        self.samples.push(row.samples);
        self.units.push(units.map_or(-1, i64::from));
    }
}

struct Row<T> {
    parent: Option<usize>,
    /// None for the root and what is left out.
    item: Option<T>,
    /// How many children of the parent are left out, of the row that counts them.
    left_out: usize,
    ns: u64,
    estimated_ns: u64,
    samples: u64,
    units: u32,
}

/// What a part of a tree is of: a kind of work is told whatever its time,
/// before the items, which are told by time and the smallest left out.
trait Kind {
    fn is_work(&self) -> bool {
        false
    }
}

impl Kind for Here {
    fn is_work(&self) -> bool {
        matches!(
            self,
            Here::Body
                | Here::Declarations
                | Here::Within(None)
                | Here::Undivided
                | Here::Outside
                | Here::Nowhere
        )
    }
}

impl Kind for Item {}

impl Kind for Step {
    fn is_work(&self) -> bool {
        matches!(self, Step::Matches)
    }
}

impl<T: Copy + Eq + std::hash::Hash + Ord + Kind> Part<T> {
    /// Adds another tree as a child, without its units, as far as a depth
    /// below it.
    fn adopt(&mut self, item: T, other: &Part<T>, depth: usize) {
        let other = other.pruned(depth);
        self.children
            .entry(item)
            .or_default()
            .merge(&other, &|t| t, &Units::default());
    }

    /// The tree as far as a depth below it: what is deeper is in the time of
    /// the parts there.
    fn pruned(&self, depth: usize) -> Part<T> {
        Part {
            ns: self.ns,
            estimated_ns: self.estimated_ns,
            samples: self.samples,
            units: self.units.clone(),
            children: match depth {
                0 => HashMap::new(),
                _ => self
                    .children
                    .iter()
                    .map(|(t, p)| (*t, p.pruned(depth - 1)))
                    .collect(),
            },
        }
    }

    fn add_time(&mut self, ns: u64, estimated_ns: u64, samples: u64) {
        self.ns += ns;
        self.estimated_ns += estimated_ns;
        self.samples += samples;
    }

    /// Adds another tree, its items as `map` tells, of `units`.
    fn merge(&mut self, other: &Part<T>, map: &impl Fn(T) -> T, units: &Units) {
        self.ns += other.ns;
        self.estimated_ns += other.estimated_ns;
        self.samples += other.samples;
        self.units.add(units);
        for (item, part) in &other.children {
            self.children
                .entry(map(*item))
                .or_default()
                .merge(part, map, units);
        }
    }

    fn add<'a>(&mut self, path: impl Iterator<Item = &'a T>, ns: u64, samples: u64, units: &Units)
    where
        T: 'a,
    {
        let mut part = self;
        let here = |part: &mut Part<T>| {
            part.ns += ns;
            if samples > 0 {
                part.estimated_ns += ns;
            }
            part.samples += samples;
            part.units.add(units);
        };
        here(part);
        for item in path {
            part = part.children.entry(*item).or_default();
            here(part);
        }
    }

    /// Adds units to the parts of a path that are there already.
    fn mark<'a>(&mut self, path: impl Iterator<Item = &'a T>, units: &Units)
    where
        T: 'a,
    {
        let mut part = self;
        part.units.add(units);
        for item in path {
            let Some(child) = part.children.get_mut(item) else {
                return;
            };
            part = child;
            part.units.add(units);
        }
    }

    /// As far as the limits keep, of the first level and of those below, and
    /// the share of the whole that parts have (`all` of the first level: any).
    fn rows(&self, first: Limit, below: Limit, all: bool) -> Vec<Row<T>> {
        let mut rows = vec![Row {
            parent: None,
            item: None,
            left_out: 0,
            ns: self.ns,
            estimated_ns: self.estimated_ns,
            samples: self.samples,
            units: self.units.count(),
        }];
        let least = self.ns / MIN_SHARE;
        let first_least = if all { 0 } else { least };
        self.children_rows(0, (first_least, least), (first, below), &mut rows);
        rows
    }

    /// With the limits of this level and of those below.
    fn children_rows(
        &self,
        parent: usize,
        (least, least_below): (u64, u64),
        (limit, limit_below): (Limit, Limit),
        rows: &mut Vec<Row<T>>,
    ) {
        let mut list: Vec<(&T, &Part<T>)> = self.children.iter().collect();
        list.sort_by_key(|(item, part)| (std::cmp::Reverse(part.ns), **item));
        // Kinds of work, in their order.
        let (mut work, list): (Vec<_>, Vec<_>) =
            list.into_iter().partition(|(item, _)| item.is_work());
        work.sort_by_key(|(item, _)| **item);
        for (item, part) in work {
            rows.push(Row {
                parent: Some(parent),
                item: Some(*item),
                left_out: 0,
                ns: part.ns,
                estimated_ns: part.estimated_ns,
                samples: part.samples,
                units: part.units.count(),
            });
            part.children_rows(
                rows.len() - 1,
                (least_below, least_below),
                (limit_below, limit_below),
                rows,
            );
        }
        let mut large = list.iter().take_while(|(_, p)| p.ns >= least).count();
        // Of a large part, the largest few are told however small: they can be
        // many alike (the lines of one function, say).
        if least > 0 && self.ns >= least * LARGE_PART {
            large = large.max(list.len().min(FEW));
        }
        // Few are told rather than counted together.
        if list.len() <= FEW {
            large = list.len();
        }
        let large = match limit {
            Limit::All => list.len(),
            Limit::Count(_) => limit.keep(large),
        };
        let (kept, left) = list.split_at(large);
        for (item, part) in kept {
            rows.push(Row {
                parent: Some(parent),
                item: Some(**item),
                left_out: 0,
                ns: part.ns,
                estimated_ns: part.estimated_ns,
                samples: part.samples,
                units: part.units.count(),
            });
            part.children_rows(
                rows.len() - 1,
                (least_below, least_below),
                (limit_below, limit_below),
                rows,
            );
        }
        if !left.is_empty() {
            let mut units = Units::default();
            left.iter().for_each(|(_, p)| units.add(&p.units));
            rows.push(Row {
                parent: Some(parent),
                item: None,
                left_out: left.len(),
                ns: left.iter().map(|(_, p)| p.ns).sum(),
                estimated_ns: left.iter().map(|(_, p)| p.estimated_ns).sum(),
                samples: left.iter().map(|(_, p)| p.samples).sum(),
                units: units.count(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions;
    use crate::invocation::test_value;

    /// main.cc:3 -> outer<int> -> Box<int> (class) -> helper<int>, sampled; and
    /// helper<int> from main.cc:9 on its own. Each sample is 40 ms.
    fn record(pid: u32) -> Invocation {
        Invocation::from_slice(&serde_json::to_vec(&value(pid)).unwrap()).unwrap()
    }

    fn value(pid: u32) -> serde_json::Value {
        const MS: u64 = 1_000_000;
        test_value(serde_json::json!({
            "process": {"pid": pid, "ppid": 0, "cwd": "/p", "argv": []},
            "time": {"start_ns": 0, "end_ns": 1000 * MS, "user_ns": 0, "sys_ns": 0},
            "phase_marks": {"start_unit": 100 * MS, "first_pass": 500 * MS},
            "functions": {
                "list": [["outer<int>", "_Zo", 0, 1, 70, 1], ["helper<int>", "_Zh", 0, 2, 30, 1],
                         ["helper<int>.isra", "_Zh.isra.0", 0, 2, 5, 1]],
                "files": ["/p/a.h"], "passes": [[], [], []],
                "bodies": [[0, 0, 1, 1, 1], [0, 0, 1, 1, 2], null], "requests": [1, 3, -1], "identities": [null, null, null], "code": [null, null, null], "inlined": [[], [], []]
            },
            "requests": {
                "items": [[4, -1, "", 0, 3, "", 0], [0, 0, "", -1, 0, "", 0], [1, -1, "Box<int>", -1, 0, "", 7],
                          [0, 1, "", -1, 0, "", 0], [4, -1, "", 0, 9, "", 0], [5, -1, "", 0, 0, "", 0]],
                "files": ["/p/main.cc"],
                "class_templates": [["Box<T>", "/p/a.h", 5]], "classes": [[0, 7]], "instances": [], "nodes": [[-1, 0, 0, 0, 0, 0], [0, 1, 40 * MS, 40, 40 * MS, 40], [1, 2, 40 * MS, 40, 40 * MS, 40],
                          [2, 3, 40 * MS, 40, 40 * MS, 40], [-1, 4, 0, 0, 0, 0], [4, 3, 40 * MS, 40, 40 * MS, 40], [-1, 5, 20 * MS, 20, 20 * MS, 20]],
                "samples": 200, "lexing_ns": 20 * MS, "lost_ns": 0
            },
        }))
    }

    fn analysis(records: &[Invocation]) -> Analysis<'_> {
        let project = Box::leak(Box::new(Project::new(
            std::path::Path::new("/p"),
            Default::default(),
        )));
        let functions = Box::leak(Box::new(functions::analyze(records, project)));
        analyze(records, functions, project)
    }

    #[test]
    fn with_what_is_requested() {
        let records = [record(1), record(2)];
        let a = analysis(&records);
        let totals = a.totals();
        let of = |name: &str| &totals[a.names.iter().position(|n| n == name).unwrap()];
        // 400 ms of front end for 200 ms of samples, in two units.
        const S: u64 = 2 * 2 * 40_000_000;
        assert_eq!(of("outer<...>").front, [2 * S, S, 0, 0]);
        assert_eq!(of("outer<...>").own_ns, S);
        assert_eq!(of("Box<...>").front, [S, S, 0, 0]);
        assert_eq!(of("helper<...>").front, [2 * S, 0, 0, 0]);
        assert_eq!(of("helper<...>").units.count(), 2);
    }

    /// The names of a tree's rows with their parents'.
    fn told(tree: &TreeColumns, strings: &Strings) -> Vec<(i64, String)> {
        let name = |i: usize| match tree.what[i] {
            MATCHES => "matches".to_owned(),
            LEFT_OUT => format!("{} others", tree.name[i]),
            _ => strings.table[tree.name[i] as usize].clone(),
        };
        (1..tree.what.len())
            .map(|i| (tree.parent[i], name(i)))
            .collect()
    }

    fn of<'a>(
        c: &RequestColumns,
        details: &'a [TemplateDetails],
        strings: &Strings,
        name: &str,
    ) -> (usize, &'a TemplateDetails) {
        let is = |&n: &Sid| strings.table[n as usize] == name;
        let row = c.name.iter().position(is).unwrap();
        (row, &details[row])
    }

    #[test]
    fn trees_add_up_whatever_the_limits() {
        let records = [record(1), record(2)];
        let a = analysis(&records);
        for limit in ["1", "all"] {
            let limits = Limits::parse(&[limit.to_owned()]).unwrap();
            let mut strings = Strings::default();
            let mut details = Vec::new();
            let c = a.columns(
                &limits,
                &mut Sources::new(std::path::Path::new("/nowhere"), &Copies::default(), None),
                &mut strings,
                &mut |_, d| details.push(d),
            );
            assert_eq!(c.few_samples, 0);
            for (row, d) in details.iter().enumerate() {
                let front: u64 = c.front.iter().map(|f| f[row]).sum();
                for t in [&d.down, &d.up] {
                    assert_eq!(t.ns[0], front);
                    let mut below = vec![0; t.ns.len()];
                    for (i, &p) in t.parent.iter().enumerate().skip(1) {
                        below[p as usize] += t.ns[i];
                    }
                    assert!(below.iter().zip(&t.ns).all(|(b, ns)| b <= ns));
                    // The first level is all of it, also by what is left out.
                    assert_eq!(below[0], front);
                }
            }
        }
    }

    #[test]
    fn instances_are_told_by_their_arguments() {
        let mut one = value(1);
        // Another instance of the same template, in one unit; and matching.
        one["functions"]["list"][1][0] = "helper<char>".into();
        one["functions"]["list"][1][1] = "_Zhc".into();
        one["requests"]["items"][2] = serde_json::json!([2, -1, "Box<T>", -1, 0, "int, ?", 0]);
        let one = Invocation::from_slice(&serde_json::to_vec(&one).unwrap()).unwrap();
        let records = [one, record(2)];
        let mut strings = Strings::default();
        let a = analysis(&records);
        let mut details = Vec::new();
        let c = a.columns(
            &Limits::default(),
            &mut Sources::new(std::path::Path::new("/nowhere"), &Copies::default(), None),
            &mut strings,
            &mut |_, d| details.push(d),
        );
        let (row, helper) = of(&c, &details, &strings, "helper<...>");
        assert_eq!(
            (c.instances[row], c.several_ns[row], c.kind[row]),
            (2, 0, 0)
        );
        assert_eq!(
            told(&helper.down, &strings),
            [
                (0, "helper<char>".to_owned()),
                (0, "helper<int>".to_owned())
            ]
        );
        assert!(helper.down.key[1..].iter().all(|&k| k >= 0));
        assert_eq!(
            told(&helper.up, &strings),
            [
                (0, "Box<...>".to_owned()),
                (1, "outer<...>".to_owned()),
                (2, "main.cc:3".to_owned()),
                (0, "main.cc:9".to_owned())
            ]
        );
        let (row, outer) = of(&c, &details, &strings, "outer<...>");
        let front: u64 = c.front.iter().map(|f| f[row]).sum();
        assert_eq!((c.instances[row], c.several_ns[row]), (1, front));
        assert_eq!(told(&outer.down, &strings)[0], (0, "outer<int>".to_owned()));
        let (row, boxes) = of(&c, &details, &strings, "Box<...>");
        assert_eq!(c.kind[row], 1);
        let boxes = told(&boxes.down, &strings);
        assert!(boxes.contains(&(0, "Box<int>".to_owned())));
        assert!(boxes.contains(&(0, "matches".to_owned())));
        assert!(boxes.iter().any(|(_, n)| n == "Box<...> with <int, ?>"));

        // Where each is requested from first, and in which units.
        assert_eq!(a.origins.len(), 3);
        let places: Vec<&HashMap<u32, Units>> = a.origins.values().collect();
        assert!(
            places
                .iter()
                .all(|p| p.len() == 1 && p.keys().all(|&at| a.places[at as usize] == "main.cc:3"))
        );
        assert_eq!(
            places
                .iter()
                .flat_map(|p| p.values())
                .map(Units::count)
                .sum::<u32>(),
            2 + 1 + 1
        );
    }

    #[test]
    fn units_are_those_that_have_a_part() {
        let mut other = value(2);
        for node in other["requests"]["nodes"].as_array_mut().unwrap() {
            for i in 2..6 {
                node[i] = 0.into();
            }
        }
        // Still something to tell the front end's time by.
        other["requests"]["lexing_ns"] = 1_000_000.into();
        let other = Invocation::from_slice(&serde_json::to_vec(&other).unwrap()).unwrap();
        let records = [record(1), other];
        let mut strings = Strings::default();
        let mut details = Vec::new();
        let c = analysis(&records).columns(
            &Limits::default(),
            &mut Sources::new(std::path::Path::new("/nowhere"), &Copies::default(), None),
            &mut strings,
            &mut |_, d| details.push(d),
        );
        let (_, outer) = of(&c, &details, &strings, "outer<...>");
        // Down to what it requests, and up to where it starts.
        assert_eq!(told(&outer.down, &strings)[0].1, "outer<int>");
        assert_eq!(outer.down.units[1], 2);
        assert_eq!(outer.up.units[1], 2);
        // A class's are known where it is told as an instance only.
        let (_, boxes) = of(&c, &details, &strings, "Box<...>");
        assert_eq!((boxes.down.units[1], boxes.up.units[1]), (2, -1));
        assert!(outer.down.ns[0] > 0);
    }

    #[test]
    fn a_unit_by_the_files_it_is_for() {
        const MS: u64 = 1_000_000;
        let records = [record(1)];
        let mut strings = Strings::default();
        let a = analysis(&records);
        let project = Project::new(std::path::Path::new("/p"), Default::default());
        let functions = functions::analyze(&records, &project);
        let none = Copies::default();
        let mut sources = Sources::new(std::path::Path::new("/nowhere"), &none, None);
        let mut fronts = Vec::new();
        a.unit_front_ends(
            &records,
            &functions,
            &Limits::default(),
            Files {
                project: &project,
                pages: &Default::default(),
                trees: true,
            },
            &mut sources,
            &mut strings,
            &mut |_, front| fronts.push(front),
        );
        let front = fronts[0].as_ref().unwrap();
        // 400 ms of front end; the two bodies take a nanosecond each.
        assert_eq!(front.rest_ns, 400 * MS - 2);
        let t = &front.tree;
        let told: Vec<(i64, u8, String)> = (1..t.what.len())
            .map(|i| {
                let name = match t.what[i] {
                    FILE => strings.table[t.name[i] as usize].clone(),
                    INSTANCE | FUNCTION => strings.table[t.name[i] as usize].clone(),
                    _ => t.name[i].to_string(),
                };
                (t.parent[i], t.what[i], name)
            })
            .collect();
        let at = |what: u8, name: &str| {
            told.iter()
                .position(|t| t.1 == what && t.2 == name)
                .unwrap()
                + 1
        };
        assert_eq!(told[0], (0, FILE, "main.cc".to_owned()));
        // In no function's body: the bodies are in a.h. Kinds of work come
        // first under a file: declarations, then that.
        let outside = (1..t.what.len()).find(|&i| t.what[i] == WITHIN).unwrap();
        assert_eq!((outside, t.name[outside], t.parent[outside]), (3, -1, 1));
        assert_eq!(t.what[2], DECLARATIONS);
        let line = |n: i64| {
            (1..t.what.len())
                .find(|&i| t.what[i] == LINE && t.line[i] == n)
                .unwrap()
        };
        let outer = at(INSTANCE, "outer<int>");
        assert_eq!((t.parent[outer], t.parent[line(3)]), (line(3) as i64, 3));
        assert_eq!(t.parent[line(9)], 3);
        // All of the front end, as there is no preprocessing; the bodies
        // measured. Less what rounding the samples' parts loses.
        assert!(t.ns[0] <= 400 * MS && t.ns[0] + 10 >= 400 * MS);
        // Its body and that of helper<int>, which it requests.
        assert_eq!(t.ns[outer] - t.estimated_ns[outer], 2);
        // 120 of 180 samples outside of bodies, from line 3; 20 at declarations.
        let share = |i: usize| t.estimated_ns[i] as f64 / front.rest_ns as f64;
        assert!((share(outer) - 120.0 / 180.0).abs() < 1e-6);
        assert!((share(at(DECLARATIONS, "-1")) - 20.0 / 180.0).abs() < 1e-6);
    }

    #[test]
    fn instances_have_their_own_bodies() {
        // Two instances of a template, instantiated at the end of the unit:
        // the lines of its body are theirs, the bodies each one's.
        let mut v = value(1);
        v["functions"] = serde_json::json!({
            "list": [["f<int>", "_Zi", 0, 1, 0, 1], ["f<long>", "_Zl", 0, 1, 0, 1]],
            "files": ["/p/a.h"], "passes": [[], []],
            "bodies": [[0, 0, 3, 3, 5], [0, 0, 5, 5, 5]], "requests": [-1, -1], "identities": [null, null], "code": [null, null], "inlined": [[], []]
        });
        let records =
            [Invocation::from_slice(&serde_json::to_vec(&test_value(v)).unwrap()).unwrap()];
        let a = analysis(&records);
        let project = Project::new(std::path::Path::new("/p"), Default::default());
        let functions = functions::analyze(&records, &project);
        let none = Copies::default();
        let mut sources = Sources::new(std::path::Path::new("/nowhere"), &none, None);
        let mut strings = Strings::default();
        let (_, _, of) = a.unit_front_ends(
            &records,
            &functions,
            &Limits::default(),
            Files {
                project: &project,
                pages: &Default::default(),
                trees: false,
            },
            &mut sources,
            &mut strings,
            &mut |_, _| {},
        );
        let key = |i: usize| Sid::from(functions.rows[0][i].key.unwrap());
        for (i, ns) in [(0, 3), (1, 5)] {
            let requests = &of.0[&key(i)];
            assert_eq!(requests.tree.children[&Here::Body].ns, ns);
            assert_eq!(requests.by_unit.ns, [ns]);
        }
    }

    #[test]
    fn lines_are_in_the_innermost_body() {
        let mut bodies = Bodies {
            by_file: HashMap::new(),
            rows: vec![(0, -1, 10, 0), (1, -1, 12, 0), (2, -1, 30, 0)],
            of_function: Vec::new(),
        };
        bodies
            .by_file
            .insert(0, vec![(10, 20, 0), (12, 14, 1), (30, 40, 2)]);
        let found: Vec<_> = [9, 10, 13, 15, 35].map(|l| bodies.within(0, l)).into();
        assert_eq!(found, [None, Some(0), Some(1), Some(0), Some(2)]);
        assert_eq!(bodies.within(1, 13), None);
        assert_eq!(bodies.around(0, 13), [0, 1]);
    }

    #[test]
    fn lines_as_the_files_are() {
        let dir = tempfile::tempdir().unwrap();
        let long = "x".repeat(200);
        std::fs::write(
            dir.path().join("a.cc"),
            format!("int a;\n  return f(1);  \n{long}\n"),
        )
        .unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        let none = Copies::default();
        let mut sources = Sources::new(dir.path(), &none, Some(later));
        assert_eq!(sources.line("a.cc", 2).as_deref(), Some("return f(1);"));
        assert_eq!(
            sources.line("a.cc", 3).map(|l| l.chars().count()),
            Some(121)
        );
        assert_eq!(sources.line("a.cc", 9), None);
        assert_eq!(sources.line("b.cc", 1), None);
        // Changed since: nothing is told of it.
        let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        assert_eq!(
            Sources::new(dir.path(), &none, Some(earlier)).line("a.cc", 2),
            None
        );
        // Of the project: as kept, whatever the file is now.
        let session = tempfile::tempdir().unwrap();
        let reads = [crate::copies::Read::of(
            serde_json::json!({
                "process": {"cwd": dir.path()}, "unit": {"main_input": "a.cc"},
                "time": {"start_ns": u64::MAX}, "includes": null,
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap()];
        crate::copies::keep(session.path(), dir.path(), &reads).unwrap();
        std::fs::write(dir.path().join("a.cc"), "changed\n").unwrap();
        let copies = Copies::load(session.path()).unwrap();
        let mut sources = Sources::new(dir.path(), &copies, Some(earlier));
        assert_eq!(sources.line("a.cc", 2).as_deref(), Some("return f(1);"));
    }

    #[test]
    fn few_samples_are_left_out() {
        let mut r = record(1);
        for n in &mut r.requests.as_mut().unwrap().nodes {
            n.3 /= 10;
            n.5 /= 10;
        }
        let records = [r];
        let c = analysis(&records).columns(
            &Limits::default(),
            &mut Sources::new(std::path::Path::new("/nowhere"), &Copies::default(), None),
            &mut Strings::default(),
            &mut |_, _| {},
        );
        assert_eq!((c.name.len(), c.few_samples), (0, 3));
    }
}
