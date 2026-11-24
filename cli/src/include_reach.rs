// SPDX-License-Identifier: Apache-2.0
//
// What is below each header: the files reached from it along the #include
// directives of a unit, also those that read nothing because the file was
// already read, and the time the unit spent preprocessing these files.
//
// A file that was read several times (one without an include guard) counts with
// the reads from files below the header, and any file with at least its longest
// read, wherever that was.
//
// Where a file was read first depends on the order of includes; what is below
// a header does not. It is what the unit spends on it now, not what leaving
// the header out would save: other files can be above the same ones, so what is
// below different headers overlaps.

use std::collections::HashMap;

use serde::Serialize;

use crate::invocation::Invocation;
use crate::limits::Limit;

/// String table index.
pub type Sid = i64;

/// The include graph of a unit, by file.
pub struct Reach {
    /// Display paths.
    pub files: Vec<String>,
    /// Time preprocessing each file itself, without the files it includes;
    /// all reads of it.
    pub own_ns: Vec<u64>,
    /// The reads of each file: the file it was included from, and that time.
    reads: Vec<Vec<(usize, u64)>>,
    /// Whether a directive in the file names a file that is not known.
    pub unknown: Vec<bool>,
    /// For each file, the files below it and itself, as bits.
    below: Vec<Vec<u64>>,
}

impl Reach {
    /// `display` gives the path to show for one.
    pub fn new(r: &Invocation, display: impl Fn(&str) -> String) -> Option<Self> {
        let inc = r.includes.as_ref()?;
        let mut files: Vec<String> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut id = |path: String| {
            *index.entry(path.clone()).or_insert_with(|| {
                files.push(path);
                files.len() - 1
            })
        };
        let of_file: Vec<usize> = inc.files.iter().map(|f| id(display(&f.path))).collect();
        let edges: Vec<(usize, Option<usize>)> = crate::include_graph::edges(r)
            .iter()
            .map(|e| {
                let to = e.to.as_ref().map(|p| id(display(&p.display().to_string())));
                (id(display(&e.from.display().to_string())), to)
            })
            .collect();

        let main = id(display(r.unit.main_input.as_deref().unwrap_or("")));

        let n = files.len();
        let mut own: Vec<u64> = inc.nodes.iter().map(|&(_, _, ns)| ns).collect();
        for &(_, parent, ns) in &inc.nodes {
            if let Some(p) = usize::try_from(parent).ok().and_then(|p| own.get_mut(p)) {
                *p = p.saturating_sub(ns);
            }
        }
        let mut reads: Vec<Vec<(usize, u64)>> = vec![Vec::new(); n];
        for (&(file, parent, _), ns) in inc.nodes.iter().zip(own) {
            let includer = match usize::try_from(parent) {
                Ok(p) => inc.nodes.get(p).and_then(|&(f, _, _)| of_file.get(f)),
                Err(_) => Some(&main),
            };
            if let (Some(&f), Some(&from)) = (of_file.get(file), includer) {
                reads[f].push((from, ns));
            }
        }
        let mut unknown = vec![false; n];
        let mut includes: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (from, to) in edges {
            match to {
                Some(to) => includes[from].push(to),
                None => unknown[from] = true,
            }
        }
        for list in &mut includes {
            list.sort_unstable();
            list.dedup();
        }
        Some(Reach {
            files,
            own_ns: reads
                .iter()
                .map(|r| r.iter().map(|&(_, ns)| ns).sum())
                .collect(),
            reads,
            unknown,
            below: below(&includes),
        })
    }

    /// The time of a file below another one.
    pub fn below_ns(&self, top: usize, file: usize) -> u64 {
        let reads = &self.reads[file];
        let inside: u64 = match reads.as_slice() {
            [] => 0,
            [(_, ns)] => *ns,
            _ if top == file => self.own_ns[file],
            _ => reads
                .iter()
                .filter(|&&(from, _)| self.is_below(top, from))
                .map(|&(_, ns)| ns)
                .sum(),
        };
        let longest = reads.iter().map(|&(_, ns)| ns).max().unwrap_or(0);
        inside.max(longest)
    }

    /// The time of a file and all below it.
    pub fn below_total(&self, file: usize) -> u64 {
        self.below(file).map(|b| self.below_ns(file, b)).sum()
    }

    fn is_below(&self, top: usize, file: usize) -> bool {
        self.below[top][file / 64] >> (file % 64) & 1 != 0
    }

    /// The files below a file and itself.
    pub fn below(&self, file: usize) -> impl Iterator<Item = usize> + '_ {
        self.below[file].iter().enumerate().flat_map(|(w, &bits)| {
            (0..64)
                .filter(move |b| bits >> b & 1 != 0)
                .map(move |b| w * 64 + b)
        })
    }
}

/// What is below each file, summed over units.
#[derive(Default)]
pub struct BuildReach {
    files: HashMap<Sid, File>,
    units: ReachUnitColumns,
}

#[derive(Default)]
struct File {
    own_ns: u64,
    below_ns: u64,
    units: u32,
    unknown_units: u32,
    /// Below it: time and units.
    below: HashMap<Sid, (u64, u32)>,
}

/// Rows per file, by path; what the limit leaves out of a file's list is a
/// count and a total.
#[derive(Serialize, Default)]
pub struct ReachColumns {
    file: Vec<Sid>,
    /// Time preprocessing the file itself.
    own_ns: Vec<u64>,
    /// With the files below it.
    below_ns: Vec<u64>,
    /// Files below it, in any unit.
    below_files: Vec<u32>,
    /// Units whose includes lead to it.
    units: Vec<u32>,
    /// Of these, those where not all that is below it is known.
    unknown_units: Vec<u32>,
    below: BelowColumns,
    by_unit: ReachUnitColumns,
}

/// The same times in each unit.
#[derive(Serialize, Default, Clone)]
struct ReachUnitColumns {
    unit: Vec<u32>,
    file: Vec<Sid>,
    own_ns: Vec<u64>,
    below_ns: Vec<u64>,
}

#[derive(Serialize, Default)]
struct BelowColumns {
    /// Row of the file.
    of: Vec<u32>,
    file: Vec<Sid>,
    ns: Vec<u64>,
    units: Vec<u32>,
    omitted: OmittedColumns,
}

#[derive(Serialize, Default)]
struct OmittedColumns {
    of: Vec<u32>,
    count: Vec<u32>,
    ns: Vec<u64>,
}

impl BuildReach {
    /// Adds a unit; `sid` interns a path, or gives None for what is no file.
    pub fn add(&mut self, unit: u32, r: &Reach, mut sid: impl FnMut(&str) -> Option<Sid>) {
        let ids: Vec<Option<Sid>> = r.files.iter().map(|f| sid(f)).collect();
        for (f, id) in ids.iter().enumerate() {
            let Some(id) = id else { continue };
            let file = self.files.entry(*id).or_default();
            file.own_ns += r.own_ns[f];
            file.units += 1;
            let mut unknown = false;
            let mut below_ns = 0;
            for b in r.below(f) {
                unknown |= r.unknown[b];
                let ns = r.below_ns(f, b);
                below_ns += ns;
                if let Some(id) = ids[b].filter(|_| b != f) {
                    let e = file.below.entry(id).or_default();
                    e.0 += ns;
                    e.1 += 1;
                }
            }
            file.below_ns += below_ns;
            file.unknown_units += u32::from(unknown);
            self.units.unit.push(unit);
            self.units.file.push(*id);
            self.units.own_ns.push(r.own_ns[f]);
            self.units.below_ns.push(below_ns);
        }
    }

    pub fn columns(&self, limit: Limit) -> ReachColumns {
        let mut c = ReachColumns {
            by_unit: self.units.clone(),
            ..Default::default()
        };
        let mut files: Vec<_> = self.files.iter().collect();
        files.sort_by_key(|(id, _)| **id);
        for (id, f) in files {
            let row = c.file.len() as u32;
            c.file.push(*id);
            c.own_ns.push(f.own_ns);
            c.below_ns.push(f.below_ns);
            c.below_files.push(f.below.len() as u32);
            c.units.push(f.units);
            c.unknown_units.push(f.unknown_units);
            let mut list: Vec<_> = f.below.iter().collect();
            list.sort_by_key(|(id, (ns, _))| (std::cmp::Reverse(*ns), **id));
            let (kept, left) = list.split_at(limit.keep(list.len()));
            let b = &mut c.below;
            for (id, (ns, units)) in kept {
                b.of.push(row);
                b.file.push(**id);
                b.ns.push(*ns);
                b.units.push(*units);
            }
            if !left.is_empty() {
                b.omitted.of.push(row);
                b.omitted.count.push(left.len() as u32);
                b.omitted.ns.push(left.iter().map(|(_, (ns, _))| ns).sum());
            }
        }
        c
    }
}

/// For each node of a graph, the nodes reached from it and itself, as bits.
fn below(next: &[Vec<usize>]) -> Vec<Vec<u64>> {
    let n = next.len();
    let words = n.div_ceil(64);
    let mut sets: Vec<Vec<u64>> = (0..n)
        .map(|i| {
            let mut bits = vec![0u64; words];
            bits[i / 64] |= 1 << (i % 64);
            bits
        })
        .collect();
    // After what they lead to, as far as there are no cycles; those take more
    // rounds.
    let order = postorder(next);
    loop {
        let mut changed = false;
        for &v in &order {
            let mut set = std::mem::take(&mut sets[v]);
            for &w in next[v].iter().filter(|&&w| w != v) {
                for (a, b) in set.iter_mut().zip(&sets[w]) {
                    changed |= *b & !*a != 0;
                    *a |= b;
                }
            }
            sets[v] = set;
        }
        if !changed {
            return sets;
        }
    }
}

fn postorder(next: &[Vec<usize>]) -> Vec<usize> {
    let mut order = Vec::with_capacity(next.len());
    let mut seen = vec![false; next.len()];
    for root in 0..next.len() {
        if seen[root] {
            continue;
        }
        seen[root] = true;
        let mut stack = vec![(root, 0)];
        while let Some((v, i)) = stack.last_mut() {
            match next[*v].get(*i) {
                Some(&w) => {
                    *i += 1;
                    if !seen[w] {
                        seen[w] = true;
                        stack.push((w, 0));
                    }
                }
                None => {
                    order.push(*v);
                    stack.pop();
                }
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit's reach, from its files, include nodes and directives.
    fn reach(nodes: serde_json::Value, directives: serde_json::Value, named: &[i64]) -> Reach {
        let files = ["string", "memory", "iostream", "ostream"];
        let files: Vec<_> = files
            .iter()
            .map(|f| serde_json::json!({"path": format!("/i/{f}"), "bytes": 1}))
            .collect();
        let value = serde_json::json!({
            "schema": crate::invocation::SCHEMA,
            "gcc": {"version": "16.2.0"},
            "process": {"pid": 1, "ppid": 0, "cwd": "/p", "argv": []},
            "unit": {"main_input": "a.cc"},
            "time": {"start_ns": 0, "end_ns": 1, "user_ns": 0, "sys_ns": 0},
            "memory": {"peak_rss_bytes": 0},
            "timevars": null,
            "passes": [],
            "includes": {"files": files, "nodes": nodes, "directives": directives, "directive_files": named},
            "status": {"errors": false},
            "diagnostics": {"markers_without_pass": 0, "stale_pass_frames": 0, "timer_owned": false, "finish_ns": 0}
        });
        let r = Invocation::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap();
        Reach::new(&r, |p| p.rsplit('/').next().unwrap().to_owned()).unwrap()
    }

    fn under(r: &Reach, name: &str) -> (u64, Vec<String>) {
        let file = r.files.iter().position(|f| f == name).unwrap();
        let mut names: Vec<_> = r.below(file).map(|f| r.files[f].clone()).collect();
        names.sort();
        (r.below(file).map(|f| r.below_ns(file, f)).sum(), names)
    }

    #[test]
    fn what_is_below_does_not_depend_on_who_read_it() {
        // a.cc: string (> memory), then iostream > ostream (> string, skipped).
        let r = reach(
            serde_json::json!([[0, -1, 40], [1, 0, 30], [2, -1, 6], [3, 2, 5]]),
            serde_json::json!([
                [-1, "include", "string", 1, 1, 0],
                [0, "include", "memory", 1, 1, 1],
                [-1, "include", "iostream", 1, 2, 2],
                [2, "include", "ostream", 1, 1, 3],
                [3, "include", "string", 1, 1, -1]
            ]),
            &[0, 1, 2, 3, 0],
        );
        assert_eq!(
            under(&r, "string"),
            (40, vec!["memory".into(), "string".into()])
        );
        assert_eq!(under(&r, "iostream").0, 46);
        assert_eq!(under(&r, "ostream").0, 45);
        // Everything, once.
        assert_eq!(under(&r, "a.cc").0, 46);
        assert!(r.unknown.iter().all(|u| !u));

        // The other order reads them elsewhere, the same is below.
        let r = reach(
            serde_json::json!([[2, -1, 46], [3, 0, 45], [0, 1, 40], [1, 2, 30]]),
            serde_json::json!([
                [-1, "include", "iostream", 1, 1, 0],
                [0, "include", "ostream", 1, 1, 1],
                [1, "include", "string", 1, 1, 2],
                [2, "include", "memory", 1, 1, 3],
                [-1, "include", "string", 1, 2, -1]
            ]),
            &[2, 3, 0, 1, 0],
        );
        assert_eq!(under(&r, "string").0, 40);
        assert_eq!(under(&r, "iostream").0, 46);
    }

    #[test]
    fn files_read_every_time() {
        // memory has no guard: read from string (5), iostream (6) and a.cc (7).
        let r = reach(
            serde_json::json!([[0, -1, 15], [1, 0, 5], [2, -1, 7], [1, 2, 6], [1, -1, 7]]),
            serde_json::json!([
                [-1, "include", "string", 1, 1, 0],
                [0, "include", "memory", 1, 1, 1],
                [-1, "include", "iostream", 1, 2, 2],
                [2, "include", "memory", 1, 1, 3],
                [2, "include", "string", 1, 2, -1],
                [-1, "include", "memory", 1, 3, 4]
            ]),
            &[0, 1, 2, 1, 0, 1],
        );
        // string: 10, and memory once; not less than its longest read.
        assert_eq!(under(&r, "string").0, 10 + 7);
        // iostream: 1, string 10, and memory from both.
        assert_eq!(under(&r, "iostream").0, 1 + 10 + 11);
        assert_eq!(under(&r, "memory").0, 18);
        assert_eq!(under(&r, "a.cc").0, 1 + 10 + 18);
    }

    #[test]
    fn cycles_and_unknown_files() {
        // string and memory include each other; memory also something unknown.
        let r = reach(
            serde_json::json!([[0, -1, 12], [1, 0, 7], [0, 1, 2]]),
            serde_json::json!([
                [-1, "include", "string", 1, 1, 0],
                [0, "include", "memory", 1, 1, 1],
                [1, "include", "string", 1, 1, 2],
                [1, "include", "gone", 1, 2, -1]
            ]),
            &[0, 1, 0, -1],
        );
        // string twice, 5 + 2, and memory 5; a read within itself counts once.
        assert_eq!(under(&r, "string").0, 12);
        // From memory, string was read once more (2); its longest read was 5.
        assert_eq!(under(&r, "memory").0, 10);
        let memory = r.files.iter().position(|f| f == "memory").unwrap();
        assert!(r.unknown[memory]);
    }
}
