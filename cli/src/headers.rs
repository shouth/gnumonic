// SPDX-License-Identifier: Apache-2.0
//
// Headers across translation units: which units include them, and how long
// preprocessing what is below them took (`include_reach`).

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::include_reach::Reach;
use crate::invocation::{Includes, Invocation};
use crate::paths::{Project, is_pseudo_file};
use crate::records::in_parallel;
use crate::requests::UnitFiles;

/// A file as seen through the units' includes: a header, or the source of a
/// unit that another one includes.
#[derive(Debug, Clone, Default, Serialize)]
pub struct HeaderTotal {
    /// Display path (relative to the project root when below it).
    pub path: String,
    pub is_source: bool,
    /// Units whose includes read it.
    pub units_including: usize,
    /// Preprocessing (and, in C++, lexing) the header and all it includes,
    /// also what was already read, summed over units. What is below different
    /// headers overlaps.
    pub below_ns: u64,
    /// The same for the header alone.
    pub own_ns: u64,
    pub bytes: Option<u64>,
    /// Included directly by a unit's source or by a header of the project,
    /// i.e. an include the project controls (not one internal to a library).
    pub included_by_project: bool,
    /// Files below it, in any unit.
    pub files_below: usize,
    /// The times in each unit whose includes lead to it.
    #[serde(skip)]
    pub by_unit: Vec<HeaderUnit>,
}

#[derive(Debug, Clone)]
pub struct HeaderUnit {
    pub unit: u32,
    pub below_ns: u64,
    pub own_ns: u64,
}

/// The files included, by the preprocessing time below them.
pub fn analyze(records: &[Invocation], project: &Project) -> Vec<HeaderTotal> {
    let display = |r: &Invocation, path: &str| project.display(&r.process.cwd, path);
    let mains: HashSet<String> = records
        .iter()
        .filter_map(|r| r.unit.main_input.as_deref().map(|m| display(r, m)))
        .collect();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut headers: Vec<HeaderTotal> = Vec::new();
    let mut files_below: Vec<HashSet<usize>> = Vec::new();
    let mut id = |headers: &mut Vec<HeaderTotal>, path: &str| {
        if let Some(&id) = index.get(path) {
            return id;
        }
        index.insert(path.to_owned(), headers.len());
        headers.push(HeaderTotal {
            path: path.to_owned(),
            ..Default::default()
        });
        headers.len() - 1
    };
    for (unit, r) in records.iter().enumerate() {
        let (Some(inc), Some(reach)) = (&r.includes, Reach::new(r, |p| display(r, p))) else {
            continue;
        };
        let paths: Vec<String> = inc.files.iter().map(|f| display(r, &f.path)).collect();
        let mut seen = vec![false; inc.files.len()];
        for (n, &(file, _, _)) in inc.nodes.iter().enumerate() {
            let Some(f) = inc.files.get(file) else {
                continue;
            };
            if is_pseudo_file(&f.path) {
                continue;
            }
            let id = id(&mut headers, &paths[file]);
            let header = &mut headers[id];
            header.is_source = mains.contains(&paths[file]);
            header.bytes = header.bytes.or(f.bytes);
            header.included_by_project |= included_by_project(project, inc, &paths, n);
            if !std::mem::replace(&mut seen[file], true) {
                header.units_including += 1;
            }
        }

        let main = r.unit.main_input.as_deref().map(|m| display(r, m));
        let ids: Vec<Option<usize>> = reach
            .files
            .iter()
            .map(|path| {
                // A path as shown has the directory before the name of a pseudo file.
                let pseudo = path.rsplit('/').next().is_some_and(is_pseudo_file);
                (!pseudo && main.as_deref() != Some(path)).then(|| id(&mut headers, path))
            })
            .collect();
        files_below.resize_with(headers.len(), HashSet::new);
        for (f, id) in ids.iter().enumerate() {
            let Some(id) = *id else { continue };
            let mut below_ns = 0;
            for b in reach.below(f) {
                below_ns += reach.own_ns[b];
                files_below[id].extend(ids[b].filter(|_| b != f));
            }
            let own_ns = reach.own_ns[f];
            headers[id].below_ns += below_ns;
            headers[id].own_ns += own_ns;
            headers[id].by_unit.push(HeaderUnit {
                unit: unit as u32,
                below_ns,
                own_ns,
            });
        }
    }
    for (header, below) in headers.iter_mut().zip(&files_below) {
        header.files_below = below.len();
    }
    // Also files that no unit reads were reached.
    headers.retain(|h| h.units_including > 0);
    headers.sort_by(|a, b| {
        b.below_ns
            .cmp(&a.below_ns)
            .then_with(|| a.path.cmp(&b.path))
    });
    headers
}

/// Whether the read `n` of a file is by the unit's source or a file of the
/// project. `paths` are how the files of the unit are shown.
fn included_by_project(project: &Project, inc: &Includes, paths: &[String], n: usize) -> bool {
    let parent = inc.nodes[n].1;
    match usize::try_from(parent).ok().and_then(|p| inc.nodes.get(p)) {
        Some(p) => paths.get(p.0).is_some_and(|p| project.contains(p)),
        None => parent < 0,
    }
}

/// The front end's time for files (but reading them), of a header and of all
/// below it in a unit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeaderFront {
    pub own: Time,
    pub below: Time,
    /// Optimizing the functions defined in it, but instances, and with the
    /// files below it.
    pub back_own: u64,
    pub back_below: u64,
}

/// A time, the part of it estimated from samples, and how many those are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Time {
    pub ns: u64,
    pub estimated_ns: u64,
    pub samples: u64,
}

impl Time {
    pub fn add(&mut self, other: Time) {
        self.ns += other.ns;
        self.estimated_ns += other.estimated_ns;
        self.samples += other.samples;
    }
}

/// For each header and each of its units (as in `by_unit`), the front end's
/// time for it and the files below it; `by_file` is that of each file, by
/// record. Below a header are the same files as for preprocessing.
pub fn front_ends(
    records: &[Invocation],
    project: &Project,
    headers: &[HeaderTotal],
    by_file: &[UnitFiles],
) -> Vec<Vec<HeaderFront>> {
    let display = |r: &Invocation, path: &str| project.display(&r.process.cwd, path);
    let numbered: Vec<usize> = (0..records.len()).collect();
    // By unit: each header's path, and its times.
    let units: Vec<HashMap<String, HeaderFront>> = in_parallel(&numbered, |&u| {
        let r = &records[u];
        let Some(reach) = Reach::new(r, |p| display(r, p)) else {
            return HashMap::new();
        };
        let index: HashMap<&str, usize> = reach
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.as_str(), i))
            .collect();
        let mut of_file = vec![Time::default(); reach.files.len()];
        for f in &by_file[u].files {
            if let Some(&i) = index.get(f.path.as_str()) {
                of_file[i].add(Time {
                    ns: f.ns,
                    estimated_ns: f.estimated_ns,
                    samples: f.samples,
                });
            }
        }
        let mut back_of_file = vec![0u64; reach.files.len()];
        for f in &by_file[u].files {
            if let Some(&i) = index.get(f.path.as_str()) {
                back_of_file[i] += f.back_ns;
            }
        }
        // Where the front end is not told by files (C, which has no
        // instances): optimizing each function goes to the file defining it.
        if by_file[u].placed.is_empty() {
            for f in r.functions.iter() {
                if let Some(&i) = f.file.and_then(|p| index.get(display(r, p).as_str())) {
                    back_of_file[i] += f.passes_ns;
                }
            }
        }
        (0..reach.files.len())
            .map(|f| {
                let mut below = Time::default();
                let mut back_below = 0;
                for b in reach.below(f) {
                    below.add(of_file[b]);
                    back_below += back_of_file[b];
                }
                let front = HeaderFront {
                    own: of_file[f],
                    below,
                    back_own: back_of_file[f],
                    back_below,
                };
                (reach.files[f].clone(), front)
            })
            .collect()
    });
    headers
        .iter()
        .map(|h| {
            let of = |u: &HeaderUnit| units[u.unit as usize].get(&h.path).copied();
            h.by_unit
                .iter()
                .map(|u| of(u).unwrap_or_default())
                .collect()
        })
        .collect()
}
