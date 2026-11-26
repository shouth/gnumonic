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

use crate::functions::{Functions, group_key};
use crate::invocation::{BodyKind, Invocation, Phase, RequestKind};
use crate::limits::{Limit, Limits};
use crate::paths::Project;
use crate::records::in_parallel;
use crate::strings::{Sid, Strings};

/// Below this many samples a template's time says little.
const MIN_SAMPLES: u64 = 30;
/// Parts of a tree smaller than this share of the whole are counted together.
const MIN_SHARE: u64 = 100;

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

/// Units, as bits.
#[derive(Debug, Clone, Default, PartialEq)]
struct Units(Vec<u64>);

impl Units {
    fn one(unit: u32) -> Self {
        let mut bits = vec![0; unit as usize / 64 + 1];
        bits[unit as usize / 64] = 1 << (unit % 64);
        Units(bits)
    }

    fn add(&mut self, other: &Units) {
        if self.0.len() < other.0.len() {
            self.0.resize(other.0.len(), 0);
        }
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a |= b;
        }
    }

    fn count(&self) -> u32 {
        self.0.iter().map(|b| b.count_ones()).sum()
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
    parent: Vec<i64>,
    /// INSTANCE (or a template), PLACE, LEFT_OUT or MATCHES.
    what: Vec<u8>,
    /// The name in the details' strings; of what is left out, how many it is.
    name: Vec<Sid>,
    /// Of a function that some unit optimizes: its number, -1 without one.
    key: Vec<Sid>,
    /// The front end's time, with what is below, and the samples it is of.
    ns: Vec<u64>,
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

/// Where in the source functions came to be processed, by their number.
#[derive(Debug, Default, Serialize)]
pub struct OriginColumns {
    key: Vec<Sid>,
    /// The place that most units have, and how many those are.
    place: Vec<Sid>,
    units: Vec<u32>,
    /// All places.
    places: Vec<u32>,
}

/// What only the page of a template shows.
#[derive(Debug, Default, Serialize)]
pub struct TemplateDetails {
    /// Its instances and what they request.
    down: TreeColumns,
    /// What requests it, by templates.
    up: TreeColumns,
    strings: Vec<String>,
}

/// A tree of the parts of a template's time.
struct Part<T> {
    ns: u64,
    samples: u64,
    units: Units,
    children: HashMap<T, Part<T>>,
}

impl<T> Default for Part<T> {
    fn default() -> Self {
        Part {
            ns: 0,
            samples: 0,
            units: Units::default(),
            children: HashMap::new(),
        }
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
    nodes: &'a [(i64, usize, u64, u64)],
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
        let of_unit = UnitRequests {
            nodes: &req.nodes,
            items,
            scale,
            unit: of_unit,
        };

        let mut nodes: Vec<Option<u32>> = Vec::with_capacity(req.nodes.len());
        let mut way = Vec::new();
        for (n, &(parent, item, _, samples)) in req.nodes.iter().enumerate() {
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
        for (row, request) in rows.iter().zip(&r.functions.requests) {
            let (Ok(request), Some(key)) = (usize::try_from(*request), row.key) else {
                continue;
            };
            of_unit.way_up(request, &mut way);
            if let Some(Of::Instance(i)) = way.first() {
                let keys = &mut instances.list[*i as usize].keys;
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            if let Some(Of::Place(place)) = way.last() {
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
                totals[name as usize].own_ns += node.front.iter().sum::<u64>();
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
        strings: &mut Strings,
    ) -> (RequestColumns, Vec<TemplateDetails>) {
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
            (std::cmp::Reverse(total.front_ns()), &self.names[t as usize])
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
        let rows = in_parallel(&indexes, |&at| {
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
            for found in sampled {
                let (unit, path) = path_of(found);
                let (ns, samples) = (
                    unit.front_ns(found.1 as usize),
                    unit.nodes[found.1 as usize].3,
                );
                down.add(path.iter(), ns, samples, &unit.unit);
            }
            // Units can have what is in the tree without a sample in it.
            for (unit, path) in others.iter().map(path_of) {
                down.mark(path.iter(), &unit.unit);
            }
            (
                down.rows(instance_limit, limit, true),
                up.rows(limit, limit, false),
            )
        });

        let of_template = self.instances_of(&position);
        let several = self.several_ns();
        let mut details = Vec::new();
        for ((&t, (down, up)), list) in order.iter().zip(rows).zip(&of_template) {
            let total = &totals[t as usize];
            c.name.push(strings.id(&self.names[t as usize]));
            for (column, ns) in c.front.iter_mut().zip(total.front) {
                column.push(ns);
            }
            c.own_ns.push(total.own_ns);
            c.samples.push(total.samples);
            c.units.push(total.units.count());
            let instances = || list.iter().map(|&i| &self.instances[i as usize]);
            let instantiated = || instances().filter(|i| i.units.count() > 0);
            c.instances.push(instantiated().count() as u32);
            c.several_ns.push(several[t as usize]);
            // Where most units have it.
            let place = |i: &&Instance| {
                let file = i.file.map(|f| self.files[f as usize].as_str());
                (std::cmp::Reverse(i.units.count()), file, i.line)
            };
            let instance = instantiated().min_by_key(place);
            let instance = instance.or_else(|| instances().min_by_key(place));
            let kinds = || instances().map(|i| i.key.kind);
            let kind = [0, 1, 3].into_iter().find(|&k| kinds().any(|i| i == k));
            c.kind.push(kind.unwrap_or(MATCHING) as u8);
            let file = instance.and_then(|i| i.file);
            c.file
                .push(strings.opt(file.map(|f| self.files[f as usize].as_str())));
            c.line.push(instance.map_or(0, |i| i.line));

            let mut local = Strings::default();
            let down = self.instance_tree(down, &mut local);
            // Of functions every way is known.
            let functions = kind == Some(0);
            let up = self.template_tree(up, functions, &mut local);
            details.push(TemplateDetails {
                down,
                up,
                strings: local.table,
            });
        }
        (c, details)
    }

    /// Where functions came to be processed.
    pub fn origins(&self, strings: &mut Strings) -> OriginColumns {
        let mut c = OriginColumns::default();
        let mut keys: Vec<_> = self.origins.iter().collect();
        keys.sort_unstable_by_key(|(key, _)| **key);
        for (key, places) in keys {
            let most = |(place, units): (&u32, &Units)| (units.count(), std::cmp::Reverse(*place));
            let Some((units, std::cmp::Reverse(place))) = places.iter().map(most).max() else {
                continue;
            };
            c.key.push(Sid::from(*key));
            c.place.push(strings.id(&self.places[place as usize]));
            c.units.push(units);
            c.places.push(places.len() as u32);
        }
        c
    }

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

    fn instance_tree(&self, rows: Vec<Row<Step>>, local: &mut Strings) -> TreeColumns {
        let mut c = TreeColumns::default();
        for row in rows {
            let (what, name, key, units) = match row.item {
                Some(Step::Instance(i)) => {
                    let instance = &self.instances[i as usize];
                    let name = local.id(self.instance_names.of(instance.key.name));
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
        local: &mut Strings,
    ) -> TreeColumns {
        let mut c = TreeColumns::default();
        for row in rows {
            let (what, name) = match row.item {
                Some(Item::Template(n)) => (INSTANCE, local.id(&self.names[n as usize])),
                Some(Item::Place(n)) => (PLACE, local.id(&self.places[n as usize])),
                None => unnamed(&row),
            };
            c.push(&row, what, name, -1, functions.then_some(row.units));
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
        self.ns.push(row.ns);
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
    samples: u64,
    units: u32,
}

impl<T: Copy + Eq + std::hash::Hash + Ord> Part<T> {
    fn add<'a>(&mut self, path: impl Iterator<Item = &'a T>, ns: u64, samples: u64, units: &Units)
    where
        T: 'a,
    {
        let mut part = self;
        let here = |part: &mut Part<T>| {
            part.ns += ns;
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
        let large = list.iter().take_while(|(_, p)| p.ns >= least).count();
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
                "bodies": [[0, 0, 1, 1], [0, 0, 1, 1], null], "requests": [1, 3, -1]
            },
            "requests": {
                "items": [[4, -1, "", 0, 3, "", 0], [0, 0, "", -1, 0, "", 0], [1, -1, "Box<int>", -1, 0, "", 7],
                          [0, 1, "", -1, 0, "", 0], [4, -1, "", 0, 9, "", 0], [5, -1, "", 0, 0, "", 0]],
                "files": ["/p/main.cc"],
                "class_templates": [["Box<T>", "/p/a.h", 5]], "classes": [[0, 7]], "instances": [], "nodes": [[-1, 0, 0, 0], [0, 1, 40 * MS, 40], [1, 2, 40 * MS, 40],
                          [2, 3, 40 * MS, 40], [-1, 4, 0, 0], [4, 3, 40 * MS, 40], [-1, 5, 20 * MS, 20]],
                "samples": 200, "lexing_ns": 20 * MS, "lost_ns": 0
            },
        }))
    }

    fn analysis(records: &[Invocation]) -> Analysis<'_> {
        let project = Project::new(std::path::Path::new("/p"), Default::default());
        let functions = Box::leak(Box::new(functions::analyze(records, &project)));
        analyze(records, functions, &project)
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
    fn told(tree: &TreeColumns, details: &TemplateDetails) -> Vec<(i64, String)> {
        let name = |i: usize| match tree.what[i] {
            MATCHES => "matches".to_owned(),
            LEFT_OUT => format!("{} others", tree.name[i]),
            _ => details.strings[tree.name[i] as usize].clone(),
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
            let (c, details) = a.columns(&limits, &mut strings);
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
        let (c, details) = a.columns(&Limits::default(), &mut strings);
        let (row, helper) = of(&c, &details, &strings, "helper<...>");
        assert_eq!(
            (c.instances[row], c.several_ns[row], c.kind[row]),
            (2, 0, 0)
        );
        assert_eq!(
            told(&helper.down, helper),
            [
                (0, "helper<char>".to_owned()),
                (0, "helper<int>".to_owned())
            ]
        );
        assert!(helper.down.key[1..].iter().all(|&k| k >= 0));
        assert_eq!(
            told(&helper.up, helper),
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
        assert_eq!(told(&outer.down, outer)[0], (0, "outer<int>".to_owned()));
        let (row, boxes) = of(&c, &details, &strings, "Box<...>");
        assert_eq!(c.kind[row], 1);
        let boxes = told(&boxes.down, boxes);
        assert!(boxes.contains(&(0, "Box<int>".to_owned())));
        assert!(boxes.contains(&(0, "matches".to_owned())));
        assert!(boxes.iter().any(|(_, n)| n == "Box<...> with <int, ?>"));

        let origins = a.origins(&mut strings);
        let place = |i: usize| strings.table[origins.place[i] as usize].as_str();
        assert_eq!(origins.key.len(), 3);
        assert!((0..3).all(|i| place(i) == "main.cc:3" && origins.places[i] == 1));
        assert_eq!(origins.units.iter().sum::<u32>(), 2 + 1 + 1);
    }

    #[test]
    fn units_are_those_that_have_a_part() {
        let mut other = value(2);
        for node in other["requests"]["nodes"].as_array_mut().unwrap() {
            (node[2], node[3]) = (0.into(), 0.into());
        }
        // Still something to tell the front end's time by.
        other["requests"]["lexing_ns"] = 1_000_000.into();
        let other = Invocation::from_slice(&serde_json::to_vec(&other).unwrap()).unwrap();
        let records = [record(1), other];
        let mut strings = Strings::default();
        let (c, details) = analysis(&records).columns(&Limits::default(), &mut strings);
        let (_, outer) = of(&c, &details, &strings, "outer<...>");
        // Down to what it requests, and up to where it starts.
        assert_eq!(told(&outer.down, outer)[0].1, "outer<int>");
        assert_eq!(outer.down.units[1], 2);
        assert_eq!(outer.up.units[1], 2);
        // A class's are known where it is told as an instance only.
        let (_, boxes) = of(&c, &details, &strings, "Box<...>");
        assert_eq!((boxes.down.units[1], boxes.up.units[1]), (2, -1));
        assert!(outer.down.ns[0] > 0);
    }

    #[test]
    fn few_samples_are_left_out() {
        let mut r = record(1);
        for n in &mut r.requests.as_mut().unwrap().nodes {
            n.3 /= 10;
        }
        let records = [r];
        let (c, _) = analysis(&records).columns(&Limits::default(), &mut Strings::default());
        assert_eq!((c.name.len(), c.few_samples), (0, 3));
    }
}
