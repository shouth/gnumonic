// SPDX-License-Identifier: Apache-2.0
//
// A unit's #include directives as edges from the file each is in to the
// file it names, also directives that read nothing because the file was
// already read under an include guard or #pragma once (for the CSV export).
//
// A directive that read a file names the file it read. Of one that read
// nothing, the plugin has found the file as libcpp does. Where it has not, as
// in records written before it did, such a directive names a file the unit read
// before, found the same way as an earlier directive that did read: where
// libcpp starts looking depends on the directive, so it takes the file of a
// directive that read one with the same
//
//   #include "x"      name, from a file in the same directory
//   #include <x>      name
//   #include_next     name, from the same file
//
// and is left unresolved when there is none or more than one such file.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::invocation::Invocation;
use crate::summary::normalize;

/// An #include directive of a unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// The file the directive is in (absolute, normalized).
    pub from: PathBuf,
    /// The file it names, if known.
    pub to: Option<PathBuf>,
    /// "include", "include_next" or "import".
    pub directive: String,
    /// The name as written, and whether in <...>.
    pub name: String,
    pub angle: bool,
    pub line: i64,
    /// Whether the directive read the file; false when nothing was read.
    pub read: bool,
}

/// What libcpp's search for a directive's file depends on: the directive,
/// the name, and for "..." the includer's directory, for include_next the
/// includer itself.
fn key(from: &Path, directive: &str, name: &str, angle: u8) -> (String, PathBuf, String, u8) {
    let place = match (directive, angle) {
        ("include_next", _) => from.to_path_buf(),
        (_, 0) => from.parent().map(Path::to_path_buf).unwrap_or_default(),
        _ => PathBuf::new(),
    };
    (directive.to_owned(), place, name.to_owned(), angle)
}

pub fn edges(r: &Invocation) -> Vec<Edge> {
    let Some(inc) = &r.includes else {
        return Vec::new();
    };
    let cwd = Path::new(&r.process.cwd);
    let main = normalize(&cwd.join(r.unit.main_input.as_deref().unwrap_or("")));
    let files: Vec<PathBuf> = inc
        .files
        .iter()
        .map(|f| normalize(&cwd.join(&f.path)))
        .collect();
    let path_of = |node: i64| -> Option<PathBuf> {
        if node < 0 {
            return Some(main.clone());
        }
        inc.nodes
            .get(node as usize)
            .and_then(|&(file, _, _)| files.get(file))
            .cloned()
    };

    // The files that directives which read one found, by search key.
    let mut found: HashMap<(String, PathBuf, String, u8), HashSet<PathBuf>> = HashMap::new();
    for (includer, directive, name, angle, _, target) in &inc.directives {
        if *target < 0 {
            continue;
        }
        if let (Some(from), Some(to)) = (path_of(*includer), path_of(*target)) {
            found
                .entry(key(&from, directive, name, *angle))
                .or_default()
                .insert(to);
        }
    }

    let mut out = Vec::with_capacity(inc.directives.len());
    for (i, (includer, directive, name, angle, line, target)) in inc.directives.iter().enumerate() {
        let Some(from) = path_of(*includer) else {
            continue;
        };
        // What libcpp found; a file that is not there is none.
        let named = inc
            .directive_files
            .get(i)
            .and_then(|&f| usize::try_from(f).ok())
            .filter(|&f| inc.files.get(f).is_some_and(|f| f.bytes.is_some()))
            .and_then(|f| files.get(f));
        let to = if *target >= 0 {
            path_of(*target)
        } else if let Some(named) = named {
            Some(named.clone())
        } else {
            match found.get(&key(&from, directive, name, *angle)) {
                Some(files) if files.len() == 1 => files.iter().next().cloned(),
                _ => None,
            }
        };
        out.push(Edge {
            from,
            to,
            directive: directive.clone(),
            name: name.clone(),
            angle: *angle != 0,
            line: *line,
            read: *target >= 0,
        });
    }
    out
}

/// The includes the project's files have, by unit: of other project files and
/// of the headers outside of it. What those include is not part of it.
#[derive(Default)]
pub struct ProjectGraph {
    edges: HashMap<(i64, i64), u32>,
    columns: ProjectGraphColumns,
}

#[derive(Serialize, Default)]
pub struct ProjectGraphColumns {
    /// The files an include is in and names (string indices).
    from: Vec<i64>,
    to: Vec<i64>,
    /// Whether the named file is one of the project.
    to_project: Vec<bool>,
    /// The edges of each unit, and whether one of their directives read the
    /// file (or else it was already read).
    unit: Vec<u32>,
    edge: Vec<u32>,
    read: Vec<bool>,
    files: GraphFileColumns,
}

/// Each unit's files in the graph but its source: the time preprocessing what
/// is below the file in that unit (see include_reach).
#[derive(Serialize, Default)]
struct GraphFileColumns {
    unit: Vec<u32>,
    file: Vec<i64>,
    below_ns: Vec<u64>,
}

impl ProjectGraph {
    /// Adds a unit. `display` gives the path to show, relative for files of
    /// the project; `sid` interns it; `below_ns` tells the time below one.
    pub fn add(
        &mut self,
        unit: u32,
        r: &Invocation,
        display: impl Fn(&str) -> String,
        mut sid: impl FnMut(&str) -> i64,
        below_ns: impl Fn(&str) -> u64,
    ) {
        let project = |path: &str| !Path::new(path).is_absolute();
        let mut here: BTreeMap<u32, bool> = BTreeMap::new();
        let mut files: BTreeMap<i64, u64> = BTreeMap::new();
        for e in edges(r) {
            let Some(to) = &e.to else { continue };
            let from = display(&e.from.display().to_string());
            let to = display(&to.display().to_string());
            if !project(&from) || from == to {
                continue;
            }
            let key = (sid(&from), sid(&to));
            let c = &mut self.columns;
            let id = *self.edges.entry(key).or_insert_with(|| {
                c.from.push(key.0);
                c.to.push(key.1);
                c.to_project.push(project(&to));
                c.from.len() as u32 - 1
            });
            *here.entry(id).or_default() |= e.read;
            files.entry(key.1).or_insert_with(|| below_ns(&to));
        }
        for (file, ns) in files {
            let f = &mut self.columns.files;
            f.unit.push(unit);
            f.file.push(file);
            f.below_ns.push(ns);
        }
        for (edge, read) in here {
            self.columns.unit.push(unit);
            self.columns.edge.push(edge);
            self.columns.read.push(read);
        }
    }

    pub fn columns(self) -> ProjectGraphColumns {
        self.columns
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        files: &[&str],
        nodes: serde_json::Value,
        directives: serde_json::Value,
    ) -> Invocation {
        let files: Vec<_> = files
            .iter()
            .map(|p| serde_json::json!({"path": p, "bytes": null}))
            .collect();
        let value = serde_json::json!({
            "schema": crate::invocation::SCHEMA,
            "gcc": {"version": "16.2.0"},
            "process": {"pid": 1, "ppid": 0, "cwd": "/p", "argv": []},
            "unit": {"main_input": "src/a.cc"},
            "time": {"start_ns": 0, "end_ns": 1, "user_ns": 0, "sys_ns": 0},
            "memory": {"peak_rss_bytes": 0},
            "timevars": null,
            "passes": [],
            "includes": {"files": files, "nodes": nodes, "directives": directives},
            "status": {"errors": false},
            "diagnostics": {"markers_without_pass": 0, "stale_pass_frames": 0, "timer_owned": false, "finish_ns": 0}
        });
        Invocation::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap()
    }

    #[test]
    fn skipped_directives_take_the_file_found_the_same_way() {
        // src/a.cc includes "x.h" (read), then <v> (read), and src/b.h,
        // which includes "x.h" and <v> again (both skipped); inc/c.h
        // includes "x.h" from another directory (skipped, unknown).
        let r = record(
            &["/p/src/x.h", "/usr/include/v", "/p/src/b.h", "/p/inc/c.h"],
            serde_json::json!([[0, -1, 1], [1, -1, 1], [2, -1, 1], [3, -1, 1]]),
            serde_json::json!([
                [-1, "include", "x.h", 0, 1, 0],
                [-1, "include", "v", 1, 2, 1],
                [-1, "include", "b.h", 0, 3, 2],
                [2, "include", "x.h", 0, 1, -1],
                [2, "include", "v", 1, 2, -1],
                [-1, "include", "c.h", 0, 4, 3],
                [3, "include", "x.h", 0, 1, -1]
            ]),
        );
        let e = edges(&r);
        let to = |i: usize| e[i].to.as_ref().map(|p| p.display().to_string());
        assert_eq!(to(3).as_deref(), Some("/p/src/x.h"));
        assert!(!e[3].read);
        assert_eq!(e[3].from, PathBuf::from("/p/src/b.h"));
        assert_eq!(to(4).as_deref(), Some("/usr/include/v"));
        assert_eq!(to(6), None);
    }

    #[test]
    fn skipped_directives_take_the_file_libcpp_found() {
        // src/a.cc includes "x.h" (read), and inc/c.h includes "x.h" (skipped),
        // about which an earlier directive with the same search tells nothing.
        let mut r = record(
            &["/p/src/x.h", "/p/inc/c.h", "/p/inc/gone.h"],
            serde_json::json!([[0, -1, 1], [1, -1, 1]]),
            serde_json::json!([
                [-1, "include", "x.h", 0, 1, 0],
                [-1, "include", "c.h", 0, 2, 1],
                [1, "include", "x.h", 0, 1, -1],
                [1, "include", "gone.h", 0, 2, -1]
            ]),
        );
        let inc = r.includes.as_mut().unwrap();
        inc.directive_files = vec![0, 1, 0, 2];
        inc.files[0].bytes = Some(1);
        let e = edges(&r);
        assert_eq!(e[2].to, Some(PathBuf::from("/p/src/x.h")));
        assert!(!e[2].read);
        assert_eq!(e[3].to, None);
    }

    #[test]
    fn the_projects_includes() {
        // a.cc includes x.h and <v> twice; <v>'s own includes are not listed.
        let r = record(
            &["/p/src/x.h", "/usr/include/v", "/usr/include/w"],
            serde_json::json!([[0, -1, 1], [1, 0, 1], [2, 1, 1]]),
            serde_json::json!([
                [-1, "include", "x.h", 0, 1, 0],
                [0, "include", "v", 1, 1, 1],
                [1, "include", "w", 1, 1, 2],
                [-1, "include", "v", 1, 2, -1],
                [-1, "include", "v", 1, 3, -1]
            ]),
        );
        let display = |p: &str| p.strip_prefix("/p/").unwrap_or(p).to_owned();
        let mut names = Vec::new();
        let mut g = ProjectGraph::default();
        for unit in 0..2 {
            let sid = |s: &str| {
                names.iter().position(|n| n == s).unwrap_or_else(|| {
                    names.push(s.to_owned());
                    names.len() - 1
                }) as i64
            };
            g.add(unit, &r, display, sid, |p| p.len() as u64);
        }
        let c = g.columns();
        let edges: Vec<_> = (0..c.from.len())
            .map(|i| {
                (
                    names[c.from[i] as usize].as_str(),
                    names[c.to[i] as usize].as_str(),
                    c.to_project[i],
                )
            })
            .collect();
        assert_eq!(
            edges,
            [
                ("src/a.cc", "src/x.h", true),
                ("src/x.h", "/usr/include/v", false),
                ("src/a.cc", "/usr/include/v", false)
            ]
        );
        assert_eq!(c.unit, [0, 0, 0, 1, 1, 1]);
        assert_eq!(c.edge, [0, 1, 2, 0, 1, 2]);
        assert_eq!(c.read, [true, true, false, true, true, false]);
        assert_eq!(c.files.unit, [0, 0, 1, 1]);
        let files: Vec<_> = c
            .files
            .file
            .iter()
            .map(|&f| names[f as usize].as_str())
            .collect();
        assert_eq!(files[..2], ["src/x.h", "/usr/include/v"]);
        assert_eq!(c.files.below_ns[..2], [7, 14]);
    }

    #[test]
    fn include_next_depends_on_the_includer() {
        // Two wrappers each include_next <limits.h>, to different files.
        let r = record(
            &["/w1/limits.h", "/w2/limits.h", "/sys/limits.h"],
            serde_json::json!([[0, -1, 1], [1, 0, 1], [2, 1, 1]]),
            serde_json::json!([
                [-1, "include", "limits.h", 1, 1, 0],
                [0, "include_next", "limits.h", 1, 1, 1],
                [1, "include_next", "limits.h", 1, 1, 2],
                [0, "include_next", "limits.h", 1, 9, -1]
            ]),
        );
        let e = edges(&r);
        assert_eq!(e[3].to, Some(PathBuf::from("/w2/limits.h")));
    }
}
