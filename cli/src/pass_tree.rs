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

/// String table index.
pub type Sid = i64;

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

/// Self time by node.
pub type Times = HashMap<usize, u64>;

/// Pass times of functions by (unit, function key); unit -1 for all units.
#[derive(Serialize, Default)]
pub struct FunctionPasses {
    pub unit: Vec<i64>,
    pub key: Vec<Sid>,
    pub node: Vec<i64>,
    pub self_ns: Vec<u64>,
    /// What the limit left out under a node (-1: at the top, under the
    /// function): how many nodes, and their total inclusive time.
    pub omitted: Omitted,
}

#[derive(Serialize, Default)]
pub struct Omitted {
    pub unit: Vec<i64>,
    pub key: Vec<Sid>,
    pub parent: Vec<i64>,
    pub count: Vec<u32>,
    pub inclusive_ns: Vec<u64>,
}

impl FunctionPasses {
    /// Adds a function's pass times, keeping at every level as many children
    /// as the limit allows, the largest inclusive time first.
    pub fn push(&mut self, tree: &PassTree, unit: i64, key: Sid, times: &Times, limit: Limit) {
        // The nodes with time and their ancestors, with inclusive times.
        let mut inclusive: HashMap<usize, u64> = HashMap::new();
        for (&n, &ns) in times {
            let mut at = n as i64;
            while at >= 0 {
                *inclusive.entry(at as usize).or_default() += ns;
                at = tree.parent[at as usize];
            }
        }
        let mut children: HashMap<i64, Vec<usize>> = HashMap::new();
        for &n in inclusive.keys() {
            children.entry(tree.parent[n]).or_default().push(n);
        }
        let mut stack = vec![-1i64];
        while let Some(parent) = stack.pop() {
            let Some(mut kids) = children.remove(&parent) else {
                continue;
            };
            kids.sort_by(|&a, &b| inclusive[&b].cmp(&inclusive[&a]).then(a.cmp(&b)));
            let keep = limit.keep(kids.len());
            for &n in &kids[..keep] {
                self.unit.push(unit);
                self.key.push(key);
                self.node.push(n as i64);
                self.self_ns.push(times.get(&n).copied().unwrap_or(0));
                stack.push(n as i64);
            }
            if keep < kids.len() {
                let o = &mut self.omitted;
                o.unit.push(unit);
                o.key.push(key);
                o.parent.push(parent);
                o.count.push((kids.len() - keep) as u32);
                o.inclusive_ns
                    .push(kids[keep..].iter().map(|n| inclusive[n]).sum());
            }
        }
    }
}

/// Pass times summed by function key, then by node.
pub type ByKey = HashMap<Sid, Times>;

pub fn add_times(map: &mut ByKey, key: Sid, times: impl Iterator<Item = (usize, u64)>) {
    let by_node = map.entry(key).or_default();
    for (node, ns) in times {
        *by_node.entry(node).or_default() += ns;
    }
}

/// Adds every function of `map`, in key order.
pub fn push_all(out: &mut FunctionPasses, tree: &PassTree, unit: i64, map: &ByKey, limit: Limit) {
    let mut keys: Vec<&Sid> = map.keys().collect();
    keys.sort();
    for key in keys {
        out.push(tree, unit, *key, &map[key], limit);
    }
}

/// Each unit's passes on the tree: the self time, garbage collection (while
/// the node was the innermost pass) and runs of each node.
#[derive(Serialize, Default)]
pub struct UnitPasses {
    pub unit: Vec<u32>,
    pub node: Vec<i64>,
    pub self_ns: Vec<u64>,
    /// The part of `self_ns` on the unit as a whole, not on a function (0 for
    /// units without functions' pass times).
    pub whole_ns: Vec<u64>,
    pub gc_ns: Vec<u64>,
    pub count: Vec<u64>,
}

impl UnitPasses {
    pub fn push(&mut self, unit: u32, r: &Invocation, nodes: &[usize]) {
        let mut by_node: HashMap<usize, (u64, u64, u64)> = HashMap::new();
        for (p, &n) in r.passes.iter().zip(nodes) {
            let e = by_node.entry(n).or_default();
            e.0 += p.self_ns;
            e.1 += p.gc_ns;
            e.2 += p.count;
        }
        let mut on_functions: HashMap<usize, u64> = HashMap::new();
        let recorded = !r.functions.passes.is_empty();
        for f in r.functions.iter() {
            for &(p, ns) in f.pass_times {
                if let Some(&n) = nodes.get(p) {
                    *on_functions.entry(n).or_default() += ns;
                }
            }
        }
        let mut rows: Vec<_> = by_node
            .into_iter()
            .filter(|(_, (ns, gc, c))| *ns > 0 || *gc > 0 || *c > 0)
            .collect();
        rows.sort();
        for (n, (ns, gc, count)) in rows {
            self.unit.push(unit);
            self.node.push(n as i64);
            self.self_ns.push(ns);
            let functions = on_functions.get(&n).copied().unwrap_or(0);
            self.whole_ns.push(if recorded {
                ns.saturating_sub(functions)
            } else {
                0
            });
            self.gc_ns.push(gc);
            self.count.push(count);
        }
    }
}

/// For each pass node, the functions with the most time in it (inclusive of
/// nested passes), as many as the pass-functions limit keeps; unit -1 for
/// all units. What the limit leaves out of a node is a count and a total.
#[derive(Serialize, Default)]
pub struct PassFunctions {
    pub unit: Vec<i64>,
    pub node: Vec<i64>,
    pub key: Vec<Sid>,
    pub ns: Vec<u64>,
    pub omitted: PassOmitted,
}

#[derive(Serialize, Default)]
pub struct PassOmitted {
    pub unit: Vec<i64>,
    pub node: Vec<i64>,
    pub count: Vec<u32>,
    pub ns: Vec<u64>,
}

impl PassFunctions {
    /// Adds the functions of `map` (one unit, or all) under each node.
    pub fn push_all(&mut self, tree: &PassTree, unit: i64, map: &ByKey, limit: Limit) {
        let mut by_node: HashMap<usize, Vec<(Sid, u64)>> = HashMap::new();
        for (&key, times) in map {
            let mut inclusive: HashMap<usize, u64> = HashMap::new();
            for (&n, &ns) in times {
                let mut at = n as i64;
                while at >= 0 {
                    *inclusive.entry(at as usize).or_default() += ns;
                    at = tree.parent[at as usize];
                }
            }
            for (n, ns) in inclusive {
                by_node.entry(n).or_default().push((key, ns));
            }
        }
        let mut nodes: Vec<_> = by_node.into_iter().collect();
        nodes.sort_by_key(|(n, _)| *n);
        for (n, mut fns) in nodes {
            fns.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let keep = limit.keep(fns.len());
            for &(key, ns) in &fns[..keep] {
                self.unit.push(unit);
                self.node.push(n as i64);
                self.key.push(key);
                self.ns.push(ns);
            }
            if keep < fns.len() {
                let o = &mut self.omitted;
                o.unit.push(unit);
                o.node.push(n as i64);
                o.count.push((fns.len() - keep) as u32);
                o.ns.push(fns[keep..].iter().map(|f| f.1).sum());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(passes: serde_json::Value) -> Invocation {
        let value = serde_json::json!({
            "schema": crate::invocation::SCHEMA,
            "gcc": {"version": "16.2.0"},
            "process": {"pid": 1, "ppid": 0, "cwd": "/", "argv": []},
            "unit": {},
            "time": {"start_ns": 0, "end_ns": 1, "user_ns": 0, "sys_ns": 0},
            "memory": {"peak_rss_bytes": 0},
            "timevars": null,
            "passes": passes,
            "status": {"errors": false},
            "diagnostics": {"markers_without_pass": 0, "stale_pass_frames": 0, "timer_owned": false, "finish_ns": 0}
        });
        Invocation::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap()
    }

    fn pass(name: &str, parent: i64) -> serde_json::Value {
        serde_json::json!({"name": name, "type": "gimple", "list": "rest", "parent": parent,
                           "count": 1, "inclusive_ns": 0, "self_ns": 0})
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
        let whole = |r: &Invocation| {
            let mut u = UnitPasses::default();
            u.push(0, r, &nodes);
            (u.self_ns, u.whole_ns)
        };
        // Without functions' pass times it is not known.
        assert_eq!(whole(&r), (vec![50, 30], vec![0, 0]));
        r.functions = serde_json::from_value(serde_json::json!({
            "files": [],
            "list": [["f", null, -1, 0, 40, 0], ["g", null, -1, 0, 0, 0]],
            "passes": [[[0, 10], [1, 30]], []]
        }))
        .unwrap();
        assert_eq!(whole(&r), (vec![50, 30], vec![40, 0]));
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
        let times: Times = [(opt, 1), (a, 50), (b, 30), (c, 5)].into();
        let mut out = FunctionPasses::default();
        out.push(&tree, 0, 7, &times, Limit::Count(1));
        // The list and opt are kept (one child each); under opt, a only.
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
        let mut map = ByKey::new();
        add_times(&mut map, 7, [(a, 50), (opt, 1)].into_iter());
        add_times(&mut map, 8, [(a, 30)].into_iter());
        let mut out = PassFunctions::default();
        out.push_all(&tree, -1, &map, Limit::Count(1));
        // Under opt: f with 51 (its own 1 and a's 50); g left out with 30.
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
