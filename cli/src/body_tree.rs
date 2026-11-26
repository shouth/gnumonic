// SPDX-License-Identifier: Apache-2.0
//
// The front end's time in function bodies, for the HTML report: by what the
// bodies are (template instances, template definitions...), then by function
// or template, then by the functions of a template or name; in each unit and
// over all units. For each file, the same for the functions defined in it,
// over all units.
//
// Times are self times, so they add up. At each level the report keeps the
// children with the most time, as many as the limits allow; what it leaves out
// under a parent is kept as a count and a total, so children always add up to
// their parent.

use std::collections::HashMap;

use serde::Serialize;

use crate::invocation::{BodyKind, Function};
use crate::limits::{Limit, Limits};
use crate::strings::Sid;

pub const KINDS: [BodyKind; 4] = [
    BodyKind::Instance,
    BodyKind::Template,
    BodyKind::Source,
    BodyKind::Other,
];

// What a node is, and what its name then is.
const KIND: u8 = 0; // index into KINDS
const FILE: u8 = 1; // the file the functions are defined in, or -1
const GROUP: u8 = 2; // a template or function name
const FUNCTION: u8 = 3; // a function's name
const OMITTED: u8 = 4; // how many children of its parent it stands for

#[derive(Default)]
struct Node {
    ns: u64,
    bodies: u32,
    units: u32,
    children: HashMap<Sid, Node>,
}

impl Node {
    /// Adds a body under the children named by `path`, and to each of them.
    fn add(&mut self, path: &[Sid], ns: u64) {
        let mut node = self;
        for id in path {
            node = node.children.entry(*id).or_default();
            node.ns += ns;
            node.bodies += 1;
        }
    }

    fn merge(&mut self, unit: &Node) {
        self.ns += unit.ns;
        self.bodies += unit.bodies;
        self.units += 1;
        for (name, child) in &unit.children {
            self.children.entry(*name).or_default().merge(child);
        }
    }
}

/// The bodies of one unit, or of all.
#[derive(Default)]
pub struct Bodies {
    /// Kinds, groups, functions.
    by_kind: Node,
    /// Files, kinds, groups, functions.
    by_file: Node,
}

impl Bodies {
    /// Adds a unit's function: the file it is defined in, its group (template
    /// or function name) and its name.
    pub fn add(&mut self, f: &Function, file: Sid, group: Sid, name: Sid) {
        let Some(body) = f.body else { return };
        let kind = KINDS.iter().position(|k| *k == body.kind).unwrap_or(0) as Sid;
        self.by_kind.add(&[kind, group, name], body.self_ns);
        self.by_file.add(&[file, kind, group, name], body.self_ns);
    }

    /// Adds a unit's bodies to those of all units.
    pub fn merge(&mut self, unit: &Bodies) {
        self.by_kind.merge(&unit.by_kind);
        self.by_file.merge(&unit.by_file);
    }
}

/// The children each level keeps.
pub struct BodyLimits {
    groups: Limit,
    functions: Limit,
}

impl BodyLimits {
    pub fn new(limits: &Limits) -> Self {
        BodyLimits {
            groups: limits.get("body-functions"),
            functions: limits.get("body-instances"),
        }
    }

    fn of(&self, level: u8) -> Limit {
        match level {
            GROUP => self.groups,
            FUNCTION => self.functions,
            _ => Limit::All,
        }
    }
}

#[derive(Serialize, Default)]
pub struct BodyTrees {
    /// Names of the kinds.
    kinds: [&'static str; 4],
    /// The tree over all units, from kinds down.
    all: Rows,
    /// One tree per file, over all units, from the file down.
    files: Rows,
}

/// Nodes of trees, parents before their children.
#[derive(Serialize, Default)]
pub struct Rows {
    /// Row of the parent, -1 at the top.
    parent: Vec<i64>,
    /// KIND, FILE, GROUP, FUNCTION or OMITTED.
    level: Vec<u8>,
    name: Vec<Sid>,
    ns: Vec<u64>,
    bodies: Vec<u32>,
    /// Units it is in (over all units only, else 0).
    units: Vec<u32>,
}

/// What a level is, from the top down.
const BY_KIND: [u8; 3] = [KIND, GROUP, FUNCTION];
const BY_FILE: [u8; 4] = [FILE, KIND, GROUP, FUNCTION];

/// The tree of a unit's bodies, from kinds down. `sid` gives the string index
/// of a name of `bodies`; it is asked for what is kept only.
pub fn of_unit(bodies: &Bodies, limits: &BodyLimits, sid: &mut dyn FnMut(Sid) -> Sid) -> Rows {
    let mut rows = Rows::default();
    rows.push(&bodies.by_kind, &BY_KIND, limits, sid);
    rows
}

/// The trees of the bodies of all units.
pub fn of_all(bodies: &Bodies, limits: &BodyLimits, sid: &mut dyn FnMut(Sid) -> Sid) -> BodyTrees {
    let mut trees = BodyTrees {
        kinds: KINDS.map(BodyKind::name),
        all: of_unit(bodies, limits, sid),
        files: Rows::default(),
    };
    trees.files.push(&bodies.by_file, &BY_FILE, limits, sid);
    trees
}

impl Rows {
    fn push(
        &mut self,
        root: &Node,
        levels: &[u8],
        limits: &BodyLimits,
        sid: &mut dyn FnMut(Sid) -> Sid,
    ) {
        self.children(-1, root, levels, false, limits, sid);
    }

    #[allow(clippy::too_many_arguments)]
    fn children(
        &mut self,
        parent: i64,
        node: &Node,
        levels: &[u8],
        instances: bool,
        limits: &BodyLimits,
        sid: &mut dyn FnMut(Sid) -> Sid,
    ) {
        let Some((&level, below)) = levels.split_first() else {
            return;
        };
        // A name's only function is the name itself, unless it is an instance.
        if level == FUNCTION && node.children.len() < 2 && !instances {
            return;
        }
        // Largest first, equal times by name to be reproducible.
        let mut list: Vec<(&Sid, &Node)> = node.children.iter().collect();
        list.sort_by_key(|(id, n)| (std::cmp::Reverse(n.ns), **id));
        let (kept, left) = list.split_at(limits.of(level).keep(list.len()));
        for (id, child) in kept {
            let name = if level == KIND { **id } else { sid(**id) };
            let instances =
                instances || (level == KIND && KINDS[**id as usize] == BodyKind::Instance);
            let row = self.row(parent, level, name, child);
            self.children(row, child, below, instances, limits, sid);
        }
        if !left.is_empty() {
            let rest = Node {
                ns: left.iter().map(|(_, n)| n.ns).sum(),
                bodies: left.iter().map(|(_, n)| n.bodies).sum(),
                ..Node::default()
            };
            self.row(parent, OMITTED, left.len() as Sid, &rest);
        }
    }

    fn row(&mut self, parent: i64, level: u8, name: Sid, node: &Node) -> i64 {
        self.parent.push(parent);
        self.level.push(level);
        self.name.push(name);
        self.ns.push(node.ns);
        self.bodies.push(node.bodies);
        self.units.push(node.units);
        self.parent.len() as i64 - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invocation::Body;

    fn function(kind: BodyKind, self_ns: u64) -> Function<'static> {
        Function {
            name: "",
            asm_name: None,
            file: None,
            line: 0,
            passes_ns: 0,
            pass_times: &[],
            body: Some(Body {
                kind,
                clone: false,
                inclusive_ns: self_ns,
                self_ns,
                end_line: 0,
            }),
            comdat: false,
            public: false,
            declared_inline: false,
        }
    }

    fn limits(limit: Limit) -> BodyLimits {
        BodyLimits {
            groups: limit,
            functions: limit,
        }
    }

    /// Every node's children add up to it; the top nodes are returned.
    fn check(t: &Rows) -> Vec<(Sid, u64)> {
        let mut sums: HashMap<i64, u64> = HashMap::new();
        for i in 0..t.parent.len() {
            assert!(t.parent[i] < i as i64);
            *sums.entry(t.parent[i]).or_default() += t.ns[i];
        }
        for (parent, sum) in sums.into_iter().filter(|(p, _)| *p >= 0) {
            assert_eq!(sum, t.ns[parent as usize]);
        }
        (0..t.parent.len())
            .filter(|&i| t.parent[i] < 0)
            .map(|i| (t.name[i], t.ns[i]))
            .collect()
    }

    #[test]
    fn children_add_up_whatever_the_limits() {
        let mut all = Bodies::default();
        let mut units = Vec::new();
        for u in 0..2u64 {
            let mut b = Bodies::default();
            for i in 0..12 {
                let f = function(BodyKind::Instance, 10 + i as u64 + u);
                b.add(&f, i % 2, 10 + i % 4, 100 + i);
            }
            b.add(&function(BodyKind::Source, 7), -1, 9, 109);
            all.merge(&b);
            units.push(b);
        }
        for limit in [Limit::Count(1), Limit::Count(2), Limit::All] {
            let unit = of_unit(&units[0], &limits(limit), &mut |s| s);
            assert_eq!(check(&unit), [(0, 186), (2, 7)]);
            let t = of_all(&all, &limits(limit), &mut |s| s);
            assert_eq!(check(&t.all), [(0, 384), (2, 14)]);
            // Every file, whatever the limits.
            assert_eq!(check(&t.files), [(1, 198), (0, 186), (-1, 14)]);
        }
    }

    #[test]
    fn units_and_bodies_are_counted() {
        let mut all = Bodies::default();
        for _ in 0..3 {
            let mut b = Bodies::default();
            b.add(&function(BodyKind::Instance, 1), 5, 0, 1);
            b.add(&function(BodyKind::Instance, 1), 5, 0, 2);
            all.merge(&b);
        }
        let t = of_all(&all, &limits(Limit::All), &mut |s| s);
        assert_eq!(t.all.level, [KIND, GROUP, FUNCTION, FUNCTION]);
        assert_eq!(t.all.bodies, [6, 6, 3, 3]);
        assert_eq!(t.all.units, [3, 3, 3, 3]);
        assert_eq!(t.files.level, [FILE, KIND, GROUP, FUNCTION, FUNCTION]);
        assert_eq!(t.files.name, [5, 0, 0, 1, 2]);
    }
}
