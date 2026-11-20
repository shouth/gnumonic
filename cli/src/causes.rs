// SPDX-License-Identifier: Apache-2.0
//
// Causes shared across translation units: headers and templates.
//
// Experimental. Back-end cost is attributed exactly: each function's pass time
// is charged to the file that defines it (for instantiations, the template's
// file) and to its template. Front-end cost is only known per unit; the cost
// of including a header is measured separately by compiling it alone
// (`include_cost`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::invocation::Invocation;

const MAX_ROWS: usize = 50;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Causes {
    /// Files by the back-end cost of the code they define.
    pub headers: Vec<HeaderCost>,
    pub templates: Vec<TemplateCost>,
    /// Included headers by total preprocessing time across units.
    pub includes: Vec<IncludedHeader>,
    /// Units with an include tree (C and C++ compiles).
    pub units_with_includes: usize,
}

/// Back-end cost of the code a file defines, across the build.
#[derive(Debug, Clone, Serialize)]
pub struct HeaderCost {
    pub path: String,
    /// Units whose include tree contains the file.
    pub units_including: usize,
    /// Units that compiled functions defined in the file.
    pub units_compiling: usize,
    pub functions: u64,
    pub backend_ns: u64,
    /// backend_ns weighted by each unit's share of the build's wall time.
    pub backend_impact_ns: u64,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TemplateCost {
    pub template: String,
    pub file: String,
    pub units: usize,
    pub instances: u64,
    pub backend_ns: u64,
    pub backend_impact_ns: u64,
}

/// A header as seen through the units' include trees.
#[derive(Debug, Clone, Serialize)]
pub struct IncludedHeader {
    /// Display path (relative to the project root when below it).
    pub path: String,
    /// The path as the compiler opened it, made absolute.
    pub absolute_path: String,
    pub units_including: usize,
    /// Inclusive preprocessing (and, in C++, lexing) time, summed.
    pub preprocess_ns: u64,
    pub bytes: Option<u64>,
    /// Included directly by a unit's source or by a header of the project,
    /// i.e. an include the project controls (not one internal to a library).
    pub included_by_project: bool,
    /// Index (in the records) of a unit that includes it from the project.
    pub example_unit: usize,
}

pub fn analyze(records: &[Invocation], root: &Path, share_factor: &[f64]) -> Causes {
    let display = |r: &Invocation, path: &str| display_path(&r.process.cwd, path, root);

    // Back end, by defining file and by template.
    let mut headers: HashMap<String, HeaderCost> = HashMap::new();
    let mut templates: HashMap<String, TemplateCost> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        let factor = share_factor[i];
        for f in r.functions_by_file.iter().filter(|f| !f.file.is_empty()) {
            let path = display(r, &f.file);
            let h = headers.entry(path.clone()).or_insert_with(|| HeaderCost {
                path,
                units_including: 0,
                units_compiling: 0,
                functions: 0,
                backend_ns: 0,
                backend_impact_ns: 0,
                bytes: None,
            });
            h.units_compiling += 1;
            h.functions += f.functions;
            h.backend_ns += f.passes_ns;
            h.backend_impact_ns += (f.passes_ns as f64 * factor) as u64;
        }
        for t in &r.functions_by_template {
            let entry = templates
                .entry(t.template.clone())
                .or_insert_with(|| TemplateCost {
                    template: t.template.clone(),
                    file: display(r, &t.file),
                    units: 0,
                    instances: 0,
                    backend_ns: 0,
                    backend_impact_ns: 0,
                });
            entry.units += 1;
            entry.instances += t.instances;
            entry.backend_ns += t.passes_ns;
            entry.backend_impact_ns += (t.passes_ns as f64 * factor) as u64;
        }
    }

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
        let in_project: Vec<bool> = inc
            .files
            .iter()
            .map(|f| !Path::new(&display(r, &f.path)).is_absolute())
            .collect();
        for &(file, parent, ns) in &inc.nodes {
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
            let path = display(r, &f.path);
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
                    preprocess_ns: 0,
                    bytes: f.bytes,
                    included_by_project: false,
                    example_unit: i,
                });
            entry.preprocess_ns += ns;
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

    // Units' own sources are already shown per unit.
    let mut headers: Vec<HeaderCost> = headers
        .into_values()
        .filter(|h| h.backend_ns > 0 && !mains.contains(&h.path))
        .map(|mut h| {
            if let Some(inc) = includes.get(&h.path) {
                h.units_including = inc.units_including;
                h.bytes = inc.bytes;
            }
            h
        })
        .collect();
    headers.sort_by_key(|h| std::cmp::Reverse(h.backend_impact_ns));
    headers.truncate(MAX_ROWS);
    let mut templates: Vec<TemplateCost> = templates.into_values().collect();
    templates.sort_by_key(|t| std::cmp::Reverse(t.backend_impact_ns));
    templates.truncate(MAX_ROWS);
    let mut includes: Vec<IncludedHeader> = includes.into_values().collect();
    includes.sort_by_key(|h| std::cmp::Reverse(h.preprocess_ns));
    includes.truncate(200);

    Causes {
        headers,
        templates,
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
