// SPDX-License-Identifier: Apache-2.0
//
// GCC's pass pipeline as one tree shared by all units, and functions' pass
// times on it, for the HTML report.
//
// A record lists pass instances, each with the instance it is nested in. The
// same instance in different units becomes one node, identified by its path:
// the pass list, the names of the enclosing passes, and its own name, with an
// occurrence number when a name repeats under one parent (ccp, fre...).
//
// A function's time is the self time of each pass on it. The report keeps, at
// every level of nesting, the children with the largest inclusive time (self
// plus nested passes), as many as the function-passes limit allows; what it
// leaves out under a parent is kept as a count and a total, so that every
// node's inclusive time can be rebuilt exactly.

use std::collections::HashMap;

use serde::Serialize;

use crate::invocation::Invocation;
use crate::limits::Limit;
use crate::strings::Sid;

/// Nodes of the pipeline tree; `parent` is -1 for the pass lists at the top.
#[derive(Serialize, Default)]
pub struct PassTree {
    pub parent: Vec<i64>,
    pub name: Vec<Sid>,
    /// 1 for the first pass of this name under its parent, 2 for the second...
    pub occurrence: Vec<u32>,
    #[serde(skip)]
    index: HashMap<(i64, Sid, u32), usize>,
}

impl PassTree {
    fn node(&mut self, parent: i64, name: Sid, occurrence: u32) -> usize {
        if let Some(&id) = self.index.get(&(parent, name, occurrence)) {
            return id;
        }
        let id = self.parent.len();
        self.parent.push(parent);
        self.name.push(name);
        self.occurrence.push(occurrence);
        self.index.insert((parent, name, occurrence), id);
        id
    }

    /// The node of each of the record's passes. `sid` interns strings.
    pub fn nodes_of(&mut self, r: &Invocation, mut sid: impl FnMut(&str) -> Sid) -> Vec<usize> {
        let mut nodes: Vec<usize> = Vec::with_capacity(r.passes.len());
        let mut seen: HashMap<(i64, Sid), u32> = HashMap::new();
        for p in &r.passes {
            // Parents come before their nested passes in a record.
            let parent = match usize::try_from(p.parent).ok().and_then(|i| nodes.get(i)) {
                Some(&n) => n as i64,
                None => self.node(-1, sid(list_name(&p.list)), 1) as i64,
            };
            let name = sid(&p.name);
            let occurrence = seen.entry((parent, name)).or_default();
            *occurrence += 1;
            nodes.push(self.node(parent, name, *occurrence));
        }
        nodes
    }
}

/// GCC's names of its top-level pass lists.
fn list_name(list: &str) -> &str {
    match list {
        "lowering" => "all_lowering_passes",
        "small_ipa" => "all_small_ipa_passes",
        "regular_ipa" => "all_regular_ipa_passes",
        "late_ipa" => "all_late_ipa_passes",
        "rest" => "all_passes",
        other => other,
    }
}

/// The time of a function in the nodes of the tree, added up node by node.
/// Made once and used for one function after another.
pub struct Times<'a> {
    tree: &'a PassTree,
    self_ns: Vec<u64>,
    /// With the nested passes.
    inclusive: Vec<u64>,
    seen: Vec<bool>,
    /// The nodes with any time, also those that only have nested ones.
    nodes: Vec<usize>,
}

impl<'a> Times<'a> {
    pub fn new(tree: &'a PassTree) -> Self {
        let n = tree.parent.len();
        Times {
            tree,
            self_ns: vec![0; n],
            inclusive: vec![0; n],
            seen: vec![false; n],
            nodes: Vec::new(),
        }
    }

    pub fn add(&mut self, times: impl Iterator<Item = (usize, u64)>) {
        for (node, ns) in times {
            self.self_ns[node] += ns;
            let mut at = node as i64;
            while let Ok(n) = usize::try_from(at) {
                self.inclusive[n] += ns;
                if !std::mem::replace(&mut self.seen[n], true) {
                    self.nodes.push(n);
                }
                at = self.tree.parent[n];
            }
        }
    }

    pub fn clear(&mut self) {
        for n in self.nodes.drain(..) {
            self.self_ns[n] = 0;
            self.inclusive[n] = 0;
            self.seen[n] = false;
        }
    }
}

/// The self time of passes on functions (by identity key) in a unit: the
/// passes of a function that the limit keeps, at every level of nesting.
#[derive(Serialize, Default)]
pub struct FunctionPasses {
    /// Delta-coded (crate::columns): a function's rows are together.
    #[serde(serialize_with = "crate::columns::delta")]
    pub key: Vec<Sid>,
    pub node: Vec<i64>,
    pub self_ns: Vec<u64>,
    /// What the limit left out.
    pub omitted: Omitted,
}

#[derive(Serialize, Default)]
pub struct Omitted {
    pub key: Vec<Sid>,
    /// The node they are under, -1 for the function itself.
    pub parent: Vec<i64>,
    pub count: Vec<u32>,
    pub inclusive_ns: Vec<u64>,
}

impl FunctionPasses {
    /// Adds a function's passes: under each parent the largest by inclusive
    /// time. A node that is left out is so with all below it.
    pub fn push(&mut self, key: Sid, times: &Times, limit: Limit) {
        let inclusive = &times.inclusive;
        let mut children: HashMap<i64, Vec<usize>> = HashMap::new();
        for &n in &times.nodes {
            children.entry(times.tree.parent[n]).or_default().push(n);
        }
        let mut stack = vec![-1i64];
        while let Some(parent) = stack.pop() {
            let Some(mut kids) = children.remove(&parent) else {
                continue;
            };
            // Largest first, equal times in pipeline order.
            kids.sort_by(|&a, &b| inclusive[b].cmp(&inclusive[a]).then(a.cmp(&b)));
            let keep = limit.keep(kids.len());
            for &n in &kids[..keep] {
                self.key.push(key);
                self.node.push(n as i64);
                self.self_ns.push(times.self_ns[n]);
                stack.push(n as i64);
            }
            if keep < kids.len() {
                let o = &mut self.omitted;
                o.key.push(key);
                o.parent.push(parent);
                o.count.push((kids.len() - keep) as u32);
                o.inclusive_ns
                    .push(kids[keep..].iter().map(|&n| inclusive[n]).sum());
            }
        }
    }
}

/// Each unit's passes on the tree: the self time and runs of each node.
#[derive(Serialize, Default)]
pub struct UnitPasses {
    pub unit: Vec<u32>,
    pub node: Vec<i64>,
    pub self_ns: Vec<u64>,
    /// The part of `self_ns` on the unit as a whole, not on a function.
    pub whole_ns: Vec<u64>,
    pub count: Vec<u64>,
}

impl UnitPasses {
    pub fn push(&mut self, unit: u32, r: &Invocation, nodes: &[usize]) {
        let mut by_node: HashMap<usize, (u64, u64)> = HashMap::new();
        for (p, &n) in r.passes.iter().zip(nodes) {
            let e = by_node.entry(n).or_default();
            e.0 += p.self_ns;
            e.1 += p.count;
        }
        let mut on_functions: HashMap<usize, u64> = HashMap::new();
        for f in r.functions.iter() {
            for &(p, ns) in f.pass_times {
                if let Some(&n) = nodes.get(p) {
                    *on_functions.entry(n).or_default() += ns;
                }
            }
        }
        let mut rows: Vec<_> = by_node
            .into_iter()
            .filter(|(_, (ns, count))| *ns > 0 || *count > 0)
            .collect();
        rows.sort();
        for (n, (ns, count)) in rows {
            self.unit.push(unit);
            self.node.push(n as i64);
            self.self_ns.push(ns);
            let functions = on_functions.get(&n).copied().unwrap_or(0);
            self.whole_ns.push(ns.saturating_sub(functions));
            self.count.push(count);
        }
    }
}

/// For each pass node, the functions with the most time in it (inclusive), as
/// many as the limit keeps.
#[derive(Serialize, Default)]
pub struct PassFunctions {
    pub node: Vec<i64>,
    /// Delta-coded (crate::columns), as `ns`: the rows of a node are by time,
    /// the largest first, so that `ns` only goes down.
    #[serde(serialize_with = "crate::columns::delta")]
    pub key: Vec<Sid>,
    #[serde(serialize_with = "crate::columns::delta")]
    pub ns: Vec<u64>,
    pub omitted: PassOmitted,
}

#[derive(Serialize, Default)]
pub struct PassOmitted {
    pub node: Vec<i64>,
    pub count: Vec<u32>,
    pub ns: Vec<u64>,
}

impl PassFunctions {
    /// The same in one part per node of a tree of `nodes`, for each pass's
    /// page to read its own.
    pub fn by_node(self, nodes: usize) -> Vec<PassFunctions> {
        let mut out: Vec<PassFunctions> = (0..nodes).map(|_| PassFunctions::default()).collect();
        for ((node, key), ns) in self.node.into_iter().zip(self.key).zip(self.ns) {
            let part = &mut out[node as usize];
            part.node.push(node);
            part.key.push(key);
            part.ns.push(ns);
        }
        let o = self.omitted;
        for ((node, count), ns) in o.node.into_iter().zip(o.count).zip(o.ns) {
            let part = &mut out[node as usize].omitted;
            part.node.push(node);
            part.count.push(count);
            part.ns.push(ns);
        }
        out
    }
}

/// The functions with the most time in each node, of those seen so far.
pub struct Largest {
    limit: Limit,
    nodes: Vec<LargestIn>,
}

#[derive(Default, Clone)]
struct LargestIn {
    functions: Vec<(Sid, u64)>,
    count: usize,
    ns: u64,
}

impl Largest {
    pub fn new(tree: &PassTree, limit: Limit) -> Self {
        Largest {
            limit,
            nodes: vec![LargestIn::default(); tree.parent.len()],
        }
    }

    pub fn add(&mut self, key: Sid, times: &Times) {
        for &n in &times.nodes {
            let ns = times.inclusive[n];
            let node = &mut self.nodes[n];
            node.functions.push((key, ns));
            node.count += 1;
            node.ns += ns;
            // Now and then, so that it costs little and little is kept.
            if let Limit::Count(keep) = self.limit
                && node.functions.len() >= 2 * keep + 64
            {
                node.trim(self.limit);
            }
        }
    }

    /// Adds those of other functions.
    pub fn merge(&mut self, other: Largest) {
        for (node, other) in self.nodes.iter_mut().zip(other.nodes) {
            node.functions.extend(other.functions);
            node.count += other.count;
            node.ns += other.ns;
            node.trim(self.limit);
        }
    }

    pub fn finish(self) -> PassFunctions {
        let mut out = PassFunctions::default();
        for (n, mut node) in self.nodes.into_iter().enumerate() {
            node.trim(self.limit);
            for &(key, ns) in &node.functions {
                out.node.push(n as i64);
                out.key.push(key);
                out.ns.push(ns);
            }
            let left = node.count - node.functions.len();
            if left > 0 {
                let kept: u64 = node.functions.iter().map(|f| f.1).sum();
                out.omitted.node.push(n as i64);
                out.omitted.count.push(left as u32);
                out.omitted.ns.push(node.ns - kept);
            }
        }
        out
    }
}

impl LargestIn {
    /// Largest first, equal times by key to be reproducible.
    fn trim(&mut self, limit: Limit) {
        self.functions
            .sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        self.functions.truncate(limit.keep(self.functions.len()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invocation::test_record;

    fn record(passes: serde_json::Value) -> Invocation {
        test_record(serde_json::json!({"passes": passes}))
    }

    fn pass(name: &str, parent: i64) -> serde_json::Value {
        serde_json::json!({"name": name, "type": "gimple", "list": "rest", "parent": parent,
                           "instance": 0, "count": 1, "inclusive_ns": 0, "self_ns": 0, "gc_ns": 0})
    }

    /// Interns strings for a test.
    fn strings() -> impl FnMut(&str) -> Sid {
        let mut table: Vec<String> = Vec::new();
        move |s| match table.iter().position(|t| t == s) {
            Some(i) => i as Sid,
            None => {
                table.push(s.to_owned());
                table.len() as Sid - 1
            }
        }
    }

    #[test]
    fn what_passes_spend_on_no_function_is_on_the_unit() {
        let mut value = vec![pass("inline", -1), pass("ccp", -1)];
        value[0]["self_ns"] = 50.into();
        value[1]["self_ns"] = 30.into();
        let mut r = record(value.into());
        let mut sid = strings();
        let mut tree = PassTree::default();
        let nodes = tree.nodes_of(&r, &mut sid);
        r.functions = serde_json::from_value(serde_json::json!({
            "files": [],
            "list": [["f", null, -1, 0, 40, 0], ["g", null, -1, 0, 0, 0]],
            "passes": [[[0, 10], [1, 30]], []],
            "bodies": [null, null], "requests": [-1, -1], "identities": [null, null], "code": [null, null], "inlined": [[], []]
        }))
        .unwrap();
        let mut u = UnitPasses::default();
        u.push(0, &r, &nodes);
        assert_eq!((u.self_ns, u.whole_ns), (vec![50, 30], vec![40, 0]));
    }

    #[test]
    fn instances_are_nodes_by_path_and_occurrence() {
        // all_passes > opt > [ccp, loop > [ccp], ccp]
        let r = record(serde_json::json!([
            pass("opt", -1),
            pass("ccp", 0),
            pass("loop", 0),
            pass("ccp", 2),
            pass("ccp", 0)
        ]));
        let mut tree = PassTree::default();
        let mut sid = strings();
        let a = tree.nodes_of(&r, &mut sid);
        // A second unit with the same pipeline maps to the same nodes.
        let b = tree.nodes_of(&r, &mut sid);
        assert_eq!(a, b);
        // The list, opt, ccp#1, loop, loop's ccp, ccp#2.
        assert_eq!(tree.parent.len(), 6);
        assert_eq!(tree.occurrence[a[4]], 2);
        assert_eq!(tree.occurrence[a[3]], 1);
        assert_ne!(a[1], a[4]);
        assert_eq!(tree.parent[a[3]], a[2] as i64);
    }

    #[test]
    fn limits_apply_at_every_level_and_keep_totals() {
        // list(0) > opt(1) > [a(2) 50, b(3) 30, c(4) 5], opt itself 1.
        let mut tree = PassTree::default();
        let list = tree.node(-1, 100, 1);
        let opt = tree.node(list as i64, 101, 1);
        let a = tree.node(opt as i64, 102, 1);
        let b = tree.node(opt as i64, 103, 1);
        let c = tree.node(opt as i64, 104, 1);
        let mut times = Times::new(&tree);
        times.add([(opt, 1), (a, 50), (b, 30), (c, 5)].into_iter());
        let mut out = FunctionPasses::default();
        out.push(7, &times, Limit::Count(1));
        assert_eq!(out.node, [list as i64, opt as i64, a as i64]);
        assert_eq!(out.self_ns, [0, 1, 50]);
        assert_eq!(out.omitted.parent, [opt as i64]);
        assert_eq!(out.omitted.count, [2]);
        assert_eq!(out.omitted.inclusive_ns, [35]);
        // Everything adds up: kept self times plus what was left out.
        let kept: u64 = out.self_ns.iter().sum();
        assert_eq!(kept + out.omitted.inclusive_ns.iter().sum::<u64>(), 86);
    }

    #[test]
    fn pass_functions_are_inclusive_and_limited() {
        // list > opt > a; f spends 50 in a and 1 in opt itself, g 30 in a.
        let mut tree = PassTree::default();
        let list = tree.node(-1, 100, 1);
        let opt = tree.node(list as i64, 101, 1);
        let a = tree.node(opt as i64, 102, 1);
        let function = |key: Sid, ns: &[(usize, u64)]| {
            let mut times = Times::new(&tree);
            times.add(ns.iter().copied());
            let mut of_one = Largest::new(&tree, Limit::Count(1));
            of_one.add(key, &times);
            times.clear();
            assert!(times.inclusive.iter().all(|&ns| ns == 0));
            of_one
        };
        let mut largest = function(8, &[(a, 30)]);
        largest.merge(function(7, &[(a, 50), (opt, 1)]));
        let out = largest.finish();
        let at = |n: usize| out.node.iter().position(|&x| x == n as i64).unwrap();
        assert_eq!((out.key[at(opt)], out.ns[at(opt)]), (7, 51));
        let o = out
            .omitted
            .node
            .iter()
            .position(|&x| x == opt as i64)
            .unwrap();
        assert_eq!((out.omitted.count[o], out.omitted.ns[o]), (1, 30));
        assert_eq!((out.key[at(a)], out.ns[at(a)]), (7, 50));
    }
}
