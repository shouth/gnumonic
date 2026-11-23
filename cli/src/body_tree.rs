// SPDX-License-Identifier: Apache-2.0
//
// The front end's time in function bodies, for the HTML report: by what the
// bodies are (template instances, template definitions...), then by the file
// they are defined in, then by function or template, then by the functions of
// a template or name.
//
// Times are self times, so they add up. At each level the report keeps the
// children with the most time, as many as the limits allow; what it leaves out
// under a parent is kept as a count and a total, so children always add up to
// their parent.

use std::collections::HashMap;

use serde::Serialize;

use crate::invocation::{BodyKind, Function};
use crate::limits::{Limit, Limits};

/// String table index; -1 for none.
pub type Sid = i64;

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
    fn merge(&mut self, unit: &Node) {
        self.ns += unit.ns;
        self.bodies += unit.bodies;
        self.units += 1;
        for (name, child) in &unit.children {
            self.children.entry(*name).or_default().merge(child);
        }
    }
}

/// The bodies of one unit, or of all: kinds, files, groups, functions.
#[derive(Default)]
pub struct Bodies {
    root: Node,
}

impl Bodies {
    /// Adds a unit's function: the file it is defined in, its group (template
    /// or function name) and its name.
    pub fn add(&mut self, f: &Function, file: Sid, group: Sid, name: Sid) {
        let Some(body) = f.body else { return };
        let kind = KINDS.iter().position(|k| *k == body.kind).unwrap_or(0);
        let mut node = &mut self.root;
        for id in [kind as Sid, file, group, name] {
            node = node.children.entry(id).or_default();
            node.ns += body.self_ns;
            node.bodies += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.root.children.is_empty()
    }

    /// Adds a unit's bodies to those of all units.
    pub fn merge(&mut self, unit: &Bodies) {
        self.root.merge(&unit.root);
    }
}

/// The children each level keeps.
pub struct BodyLimits {
    files: Limit,
    groups: Limit,
    functions: Limit,
}

impl BodyLimits {
    pub fn new(limits: &Limits) -> Self {
        BodyLimits {
            files: limits.get("body-files"),
            groups: limits.get("body-functions"),
            functions: limits.get("body-instances"),
        }
    }
}

/// One tree per unit (-1: over all units), parents before their children.
#[derive(Serialize, Default)]
pub struct BodyTree {
    /// Names of the kinds.
    kinds: [&'static str; 4],
    unit: Vec<i64>,
    /// Row of the parent, -1 for a kind.
    parent: Vec<i64>,
    /// KIND, FILE, GROUP, FUNCTION or OMITTED.
    level: Vec<u8>,
    name: Vec<Sid>,
    ns: Vec<u64>,
    bodies: Vec<u32>,
    /// Units it is in (over all units only, else 0).
    units: Vec<u32>,
}

impl BodyTree {
    /// `sid` gives the string index of a name of `bodies`; it is asked for
    /// what is kept only.
    pub fn push(
        &mut self,
        unit: i64,
        bodies: &Bodies,
        limits: &BodyLimits,
        mut sid: impl FnMut(Sid) -> Sid,
    ) {
        self.kinds = KINDS.map(BodyKind::name);
        for kind in 0..KINDS.len() as Sid {
            if let Some(node) = bodies.root.children.get(&kind) {
                let row = self.row(unit, -1, KIND, kind, node);
                self.children(unit, row, node, FILE, kind, limits, &mut sid);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn children(
        &mut self,
        unit: i64,
        parent: i64,
        node: &Node,
        level: u8,
        kind: Sid,
        limits: &BodyLimits,
        sid: &mut impl FnMut(Sid) -> Sid,
    ) {
        // A name's only function is the name itself, unless it is an instance.
        let instance = KINDS[kind as usize] == BodyKind::Instance;
        if level > FUNCTION || (level == FUNCTION && node.children.len() < 2 && !instance) {
            return;
        }
        let limit = match level {
            FILE => limits.files,
            GROUP => limits.groups,
            _ => limits.functions,
        };
        // Largest first, equal times by name to be reproducible.
        let mut list: Vec<(&Sid, &Node)> = node.children.iter().collect();
        list.sort_by_key(|(id, n)| (std::cmp::Reverse(n.ns), **id));
        let (kept, left) = list.split_at(limit.keep(list.len()));
        for (id, child) in kept {
            let name = sid(**id);
            let row = self.row(unit, parent, level, name, child);
            self.children(unit, row, child, level + 1, kind, limits, sid);
        }
        if !left.is_empty() {
            let rest = Node {
                ns: left.iter().map(|(_, n)| n.ns).sum(),
                bodies: left.iter().map(|(_, n)| n.bodies).sum(),
                ..Node::default()
            };
            self.row(unit, parent, OMITTED, left.len() as Sid, &rest);
        }
    }

    fn row(&mut self, unit: i64, parent: i64, level: u8, name: Sid, node: &Node) -> i64 {
        self.unit.push(unit);
        self.parent.push(parent);
        self.level.push(level);
        self.name.push(name);
        self.ns.push(node.ns);
        self.bodies.push(node.bodies);
        self.units.push(node.units);
        self.unit.len() as i64 - 1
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
            }),
            comdat: false,
            public: false,
            declared_inline: false,
        }
    }

    fn limits(limit: Limit) -> BodyLimits {
        BodyLimits {
            files: limit,
            groups: limit,
            functions: limit,
        }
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
            let mut t = BodyTree::default();
            t.push(0, &units[0], &limits(limit), |s| s);
            t.push(-1, &all, &limits(limit), |s| s);
            let mut sums: HashMap<i64, u64> = HashMap::new();
            for i in 0..t.unit.len() {
                assert!(t.parent[i] < i as i64);
                *sums.entry(t.parent[i]).or_default() += t.ns[i];
            }
            for (parent, sum) in sums.into_iter().filter(|(p, _)| *p >= 0) {
                assert_eq!(sum, t.ns[parent as usize]);
            }
            let kinds: Vec<_> = (0..t.unit.len())
                .filter(|&i| t.level[i] == KIND)
                .map(|i| (t.unit[i], t.name[i], t.ns[i]))
                .collect();
            assert_eq!(kinds, [(0, 0, 186), (0, 2, 7), (-1, 0, 384), (-1, 2, 14)]);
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
        let mut t = BodyTree::default();
        t.push(-1, &all, &limits(Limit::All), |s| s);
        assert_eq!(t.level, [KIND, FILE, GROUP, FUNCTION, FUNCTION]);
        assert_eq!(t.bodies, [6, 6, 6, 3, 3]);
        assert_eq!(t.units, [3, 3, 3, 3, 3]);
    }
}
