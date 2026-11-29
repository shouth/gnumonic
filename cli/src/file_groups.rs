// SPDX-License-Identifier: Apache-2.0
//
// Files by where the preprocessor found them: the directories a build
// searches are how it tells its own headers from those of libraries it
// carries and of the system (-I, -isystem, the compiler's own). A file, also
// a unit's source, is of the deepest searched directory that has it; those
// of no searched directory are beside the sources; system directories are
// one group. What a function
// or a template is of is the group of the file it is defined in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::invocation::Invocation;
use crate::paths::{Project, normalize};

/// The groups of files, and the group of each file as reports show it.
#[derive(Debug, Clone, Default)]
pub struct FileGroups {
    /// Their names: searched directories as reports show paths, then
    /// BESIDE and SYSTEM where there are any.
    pub names: Vec<String>,
    pub system: Vec<bool>,
    /// By file as shown: the group most units have it in, and the searched
    /// directory it is in there as shown ("" beside the sources).
    pub of_file: HashMap<String, (u32, String)>,
}

pub const BESIDE: &str = "beside the sources";
pub const SYSTEM: &str = "system";

/// What a file is of in a unit.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Group {
    Dir(String),
    Beside,
    System,
}

pub fn analyze(records: &[Invocation], project: &Project) -> FileGroups {
    let mut counts: HashMap<String, HashMap<(Group, String), u32>> = HashMap::new();
    for r in records {
        let Some(inc) = &r.includes else { continue };
        let cwd = Path::new(&r.process.cwd);
        let dirs: Vec<(PathBuf, bool)> = inc
            .search_path
            .iter()
            .map(|(dir, system)| (normalize(&cwd.join(dir)), *system != 0))
            .collect();
        // The unit's source, which nothing includes, and what it includes.
        let source = r.unit.main_input.iter();
        for file in source
            .map(String::as_str)
            .chain(inc.files.iter().map(|f| f.path.as_str()))
        {
            let path = normalize(&cwd.join(file));
            // The deepest searched directory that has it.
            let found = dirs
                .iter()
                .filter(|(dir, _)| path.starts_with(dir))
                .max_by_key(|(dir, _)| dir.components().count());
            let under = found.map_or_else(String::new, |(dir, _)| {
                project.display("/", &dir.display().to_string())
            });
            let group = match found {
                Some((_, true)) => Group::System,
                Some((_, false)) => Group::Dir(under.clone()),
                None => Group::Beside,
            };
            let shown = project.display(&r.process.cwd, file);
            *counts
                .entry(shown)
                .or_default()
                .entry((group, under))
                .or_default() += 1;
        }
    }
    let mut groups: Vec<Group> = counts
        .values()
        .flat_map(|c| c.keys().map(|(g, _)| g.clone()))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    groups.sort_by_key(|g| match g {
        Group::Dir(name) => (0, name.clone()),
        Group::Beside => (1, String::new()),
        Group::System => (2, String::new()),
    });
    let index: HashMap<&Group, u32> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| (g, i as u32))
        .collect();
    let of_file = counts
        .iter()
        .map(|(file, c)| {
            let most = c
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .unwrap()
                .0;
            (file.clone(), (index[&most.0], most.1.clone()))
        })
        .collect();
    FileGroups {
        names: groups
            .iter()
            .map(|g| match g {
                Group::Dir(name) => name.clone(),
                Group::Beside => BESIDE.to_owned(),
                Group::System => SYSTEM.to_owned(),
            })
            .collect(),
        system: groups.iter().map(|g| *g == Group::System).collect(),
        of_file,
    }
}
