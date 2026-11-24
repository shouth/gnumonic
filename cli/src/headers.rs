// SPDX-License-Identifier: Apache-2.0
//
// Headers across translation units: which units include them, and how long
// preprocessing what is below them took (`include_reach`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::include_reach::Reach;
use crate::invocation::{Includes, Invocation};
use crate::paths::{display_path, in_project, is_pseudo_file};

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
pub fn analyze(records: &[Invocation], root: &Path) -> Vec<HeaderTotal> {
    let display = |r: &Invocation, path: &str| display_path(&r.process.cwd, path, root);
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
            header.included_by_project |= included_by_project(inc, &paths, n);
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
                below_ns += reach.below_ns(f, b);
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
fn included_by_project(inc: &Includes, paths: &[String], n: usize) -> bool {
    let parent = inc.nodes[n].1;
    match usize::try_from(parent).ok().and_then(|p| inc.nodes.get(p)) {
        Some(p) => paths.get(p.0).is_some_and(|p| in_project(p)),
        None => parent < 0,
    }
}
