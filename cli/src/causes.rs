// SPDX-License-Identifier: Apache-2.0
//
// Causes shared across translation units: headers and templates.
//
// Experimental. The includes tell which units include which headers and how
// long preprocessing what is below them took (`include_reach`); the cost of
// including a header is measured separately by compiling it alone
// (`include_cost`). Optimization time by function, template and defining file
// is in `functions`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::include_reach::Reach;
use crate::invocation::Invocation;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Causes {
    /// Included headers by the preprocessing time below them across units.
    pub includes: Vec<IncludedHeader>,
    /// Units with an include tree (C and C++ compiles).
    pub units_with_includes: usize,
}

/// A header as seen through the units' include trees.
#[derive(Debug, Clone, Serialize)]
pub struct IncludedHeader {
    /// Display path (relative to the project root when below it).
    pub path: String,
    /// The path as the compiler opened it, made absolute.
    pub absolute_path: String,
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
    /// Index (in the records) of a unit that includes it from the project.
    pub example_unit: usize,
}

pub fn analyze(records: &[Invocation], root: &Path) -> Causes {
    let display = |r: &Invocation, path: &str| display_path(&r.process.cwd, path, root);

    // Include trees.
    let mains: HashSet<String> = records
        .iter()
        .filter_map(|r| r.unit.main_input.as_deref().map(|m| display(r, m)))
        .collect();
    let mut includes: HashMap<String, IncludedHeader> = HashMap::new();
    let mut units_with_includes = 0;
    for (i, r) in records.iter().enumerate() {
        let Some(inc) = &r.includes else { continue };
        units_with_includes += 1;
        let mut seen = vec![false; inc.files.len()];
        // A node's includer is the project's when it is the main file
        // (parent -1) or a file shown relative to the project root.
        let paths: Vec<String> = inc.files.iter().map(|f| display(r, &f.path)).collect();
        let in_project: Vec<bool> = paths.iter().map(|p| !Path::new(p).is_absolute()).collect();
        for &(file, parent, _) in &inc.nodes {
            let from_project = parent < 0
                || inc
                    .nodes
                    .get(parent as usize)
                    .is_some_and(|p| in_project.get(p.0).copied().unwrap_or(false));
            let Some(f) = inc.files.get(file) else {
                continue;
            };
            if f.path.starts_with('<') {
                continue;
            }
            let path = paths[file].clone();
            if mains.contains(&path) {
                continue;
            }
            let entry = includes
                .entry(path.clone())
                .or_insert_with(|| IncludedHeader {
                    path,
                    absolute_path: crate::summary::normalize(
                        &Path::new(&r.process.cwd).join(&f.path),
                    )
                    .display()
                    .to_string(),
                    units_including: 0,
                    below_ns: 0,
                    own_ns: 0,
                    bytes: f.bytes,
                    included_by_project: false,
                    example_unit: i,
                });
            if from_project && !entry.included_by_project {
                entry.included_by_project = true;
                entry.example_unit = i;
            }
            if !seen[file] {
                seen[file] = true;
                entry.units_including += 1;
            }
        }
    }
    for r in records {
        let Some(reach) = Reach::new(r, |p| display(r, p)) else {
            continue;
        };
        for (f, path) in reach.files.iter().enumerate() {
            if let Some(entry) = includes.get_mut(path) {
                entry.below_ns += reach.below_total(f);
                entry.own_ns += reach.own_ns[f];
            }
        }
    }

    let mut includes: Vec<IncludedHeader> = includes.into_values().collect();
    includes.sort_by(|a, b| {
        b.below_ns
            .cmp(&a.below_ns)
            .then_with(|| a.path.cmp(&b.path))
    });

    Causes {
        includes,
        units_with_includes,
    }
}

/// A path as seen by a compiler (relative to its cwd), normalized and shown
/// relative to the project root when it lies below it.
pub fn display_path(compiler_cwd: &str, path: &str, root: &Path) -> String {
    let normalized = crate::summary::normalize(&Path::new(compiler_cwd).join(path));
    normalized
        .strip_prefix(crate::summary::normalize(root))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| normalized.display().to_string())
}
