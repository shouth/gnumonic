// SPDX-License-Identifier: Apache-2.0
//
// Headers across translation units: which units include them, and how long
// preprocessing what is below them took (`include_reach`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::include_reach::Reach;
use crate::invocation::Invocation;
use crate::paths::{display_path, in_project, is_pseudo_file};

/// A header as seen through the units' includes.
#[derive(Debug, Clone, Serialize)]
pub struct HeaderTotal {
    /// Display path (relative to the project root when below it).
    pub path: String,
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
}

/// The headers, by the preprocessing time below them.
pub fn analyze(records: &[Invocation], root: &Path) -> Vec<HeaderTotal> {
    let display = |r: &Invocation, path: &str| display_path(&r.process.cwd, path, root);
    let mains: HashSet<String> = records
        .iter()
        .filter_map(|r| r.unit.main_input.as_deref().map(|m| display(r, m)))
        .collect();
    let mut headers: HashMap<String, HeaderTotal> = HashMap::new();
    for r in records {
        let Some(inc) = &r.includes else { continue };
        let paths: Vec<String> = inc.files.iter().map(|f| display(r, &f.path)).collect();
        let mut seen = vec![false; inc.files.len()];
        for (n, &(file, _, _)) in inc.nodes.iter().enumerate() {
            let Some(f) = inc.files.get(file) else {
                continue;
            };
            if is_pseudo_file(&f.path) || mains.contains(&paths[file]) {
                continue;
            }
            let header = headers
                .entry(paths[file].clone())
                .or_insert_with(|| HeaderTotal {
                    path: paths[file].clone(),
                    units_including: 0,
                    below_ns: 0,
                    own_ns: 0,
                    bytes: f.bytes,
                    included_by_project: false,
                });
            header.included_by_project |= included_by_project(inc, &paths, n);
            if !seen[file] {
                seen[file] = true;
                header.units_including += 1;
            }
        }
        if let Some(reach) = Reach::new(r, |p| display(r, p)) {
            for (f, path) in reach.files.iter().enumerate() {
                if let Some(header) = headers.get_mut(path) {
                    header.below_ns += reach.below_total(f);
                    header.own_ns += reach.own_ns[f];
                }
            }
        }
    }
    let mut headers: Vec<HeaderTotal> = headers.into_values().collect();
    headers.sort_by(|a, b| {
        b.below_ns
            .cmp(&a.below_ns)
            .then_with(|| a.path.cmp(&b.path))
    });
    headers
}

/// Whether the read `n` of a file is by the unit's source or a file of the
/// project. `paths` are how the files of the unit are shown.
pub fn included_by_project(inc: &crate::invocation::Includes, paths: &[String], n: usize) -> bool {
    let parent = inc.nodes[n].1;
    match usize::try_from(parent).ok().and_then(|p| inc.nodes.get(p)) {
        Some(p) => paths.get(p.0).is_some_and(|p| in_project(p)),
        None => parent < 0,
    }
}
