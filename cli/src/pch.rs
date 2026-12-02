// SPDX-License-Identifier: Apache-2.0
//
// Which compiler runs make precompiled headers, and which name them with
// -include (as build systems do that make them for a target). A header that a
// source includes is not among a run's arguments; it is of the project like any
// other file of it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::paths::normalize;

/// What a compiler run's arguments tell of precompiled headers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pch {
    /// The one it makes.
    makes: Option<PathBuf>,
    /// Where those can be that it names, first the ones that GCC looks for
    /// first; a list for each.
    names: Vec<Vec<PathBuf>>,
}

impl Pch {
    /// `argv` of a compiler proper.
    pub fn new(cwd: &str, argv: &[String]) -> Self {
        let cwd = Path::new(cwd);
        let mut makes = None;
        let mut named: Vec<&str> = Vec::new();
        let mut dirs = [Vec::new(), Vec::new(), Vec::new()];
        let mut args = argv.iter().map(String::as_str);
        while let Some(arg) = args.next() {
            // With the value in the same argument, or in the next one.
            let mut value = |option: &str| match arg.strip_prefix(option) {
                Some("") => args.next(),
                value => value,
            };
            if let Some(path) = value("--output-pch") {
                makes = Some(path.strip_prefix('=').unwrap_or(path));
            } else if let Some(name) = value("-include") {
                named.push(name);
            } else if let Some(dir) = value("-iquote") {
                dirs[0].push(dir);
            } else if let Some(dir) = value("-I") {
                dirs[1].push(dir);
            } else if let Some(dir) = value("-isystem") {
                dirs[2].push(dir);
            }
        }
        let dirs: Vec<&str> = std::iter::once("").chain(dirs.concat()).collect();
        let places = |name: &str| {
            let name = format!("{name}.gch");
            let mut places: Vec<PathBuf> = Vec::new();
            for dir in &dirs {
                places.push(normalize(&cwd.join(dir).join(&name)));
                if Path::new(&name).is_absolute() {
                    break;
                }
            }
            places
        };
        Pch {
            makes: makes.map(|path| normalize(&cwd.join(path))),
            names: named.into_iter().map(places).collect(),
        }
    }

    /// The header that is precompiled; it needs not be there.
    pub fn header(&self) -> Option<PathBuf> {
        let makes = self.makes.as_ref()?;
        let is_gch = makes.extension().is_some_and(|e| e == "gch");
        is_gch.then(|| makes.with_extension(""))
    }
}

/// For each run, the runs that make the precompiled headers it names.
pub fn uses(runs: &[&Pch]) -> Vec<Vec<usize>> {
    use std::collections::HashMap;
    // GCC takes one `name.gch`, or one of the files in a directory of that name.
    let mut makers: HashMap<&Path, Vec<usize>> = HashMap::new();
    for (i, pch) in runs.iter().enumerate() {
        if let Some(makes) = pch.makes.as_deref() {
            makers.entry(makes).or_default().push(i);
            if let Some(dir) = makes.parent() {
                makers.entry(dir).or_default().push(i);
            }
        }
    }
    runs.iter()
        .map(|pch| {
            let mut used: Vec<usize> = pch
                .names
                .iter()
                .filter_map(|places| places.iter().find_map(|p| makers.get(p.as_path())))
                .flatten()
                .copied()
                .collect();
            used.sort_unstable();
            used.dedup();
            used
        })
        .collect()
}

/// Wants also the runs that make what the wanted ones name.
pub fn add_used(runs: &[&Pch], wanted: &mut [bool]) {
    let made: HashSet<&Path> = runs.iter().filter_map(|p| p.makes.as_deref()).collect();
    // GCC takes one `name.gch`, or one of the files in a directory of that name.
    let dirs: HashSet<&Path> = made.iter().filter_map(|p| p.parent()).collect();
    let mut used: HashSet<&Path> = HashSet::new();
    for (pch, _) in runs
        .iter()
        .zip(wanted.iter())
        .filter(|(_, wanted)| **wanted)
    {
        for places in &pch.names {
            let found = places
                .iter()
                .find(|p| made.contains(p.as_path()) || dirs.contains(p.as_path()));
            used.extend(found.map(PathBuf::as_path));
        }
    }
    for (pch, wanted) in runs.iter().zip(wanted) {
        if let Some(makes) = &pch.makes {
            *wanted |= used.contains(makes.as_path())
                || makes.parent().is_some_and(|dir| used.contains(dir));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pch(argv: &[&str]) -> Pch {
        let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
        Pch::new("/b", &argv)
    }

    fn used(runs: &[&[&str]], wanted: &[bool]) -> Vec<bool> {
        let runs: Vec<Pch> = runs.iter().map(|argv| pch(argv)).collect();
        let mut wanted = wanted.to_vec();
        add_used(&runs.iter().collect::<Vec<_>>(), &mut wanted);
        wanted
    }

    #[test]
    fn made_and_named() {
        let made = pch(&["cc1plus", "p.hxx.cxx", "--output-pch", "x.dir/p.hxx.gch"]);
        assert_eq!(made.header(), Some("/b/x.dir/p.hxx".into()));
        assert_eq!(made, pch(&["--output-pch=x.dir/p.hxx.gch"]));
        assert_eq!(pch(&["-o", "p.hxx.gch"]).header(), None);
        assert_eq!(
            pch(&[
                "-I", "/i", "-include", "p.h", "-isystem", "s", "-Ij", "-iquoteq"
            ])
            .names,
            [[
                "/b/p.h.gch",
                "/b/q/p.h.gch",
                "/i/p.h.gch",
                "/b/j/p.h.gch",
                "/b/s/p.h.gch"
            ]
            .map(PathBuf::from)]
        );
        assert_eq!(
            pch(&["-include/x/p.h", "-I/i"]).names,
            [[PathBuf::from("/x/p.h.gch")]]
        );
    }

    #[test]
    fn what_wanted_runs_name_is_wanted() {
        let runs: &[&[&str]] = &[
            &["--output-pch", "a/p.h.gch", "-include", "/b/a/p.h"],
            &["--output-pch", "c/p.h.gch", "-include", "/b/c/p.h"],
            &["-include", "/b/a/p.h"],
            &["-include", "/b/c/p.h"],
            &["-include", "other.h"],
        ];
        let all = |wanted: [bool; 3]| used(runs, &[&[false; 2][..], &wanted].concat());
        assert_eq!(all([true, false, false])[..2], [true, false]);
        assert_eq!(all([false, true, false])[..2], [false, true]);
        assert_eq!(
            all([false, false, true]),
            [false, false, false, false, true]
        );
        // What is already wanted stays it.
        assert_eq!(used(&runs[..2], &[true, false]), [true, false]);
    }

    #[test]
    fn the_first_that_is_made_is_the_one() {
        let runs: &[&[&str]] = &[
            &["--output-pch=j/p.h.gch"],
            &["--output-pch=i/p.h.gch/O2"],
            &["-include", "p.h", "-Ii", "-Ij"],
        ];
        assert_eq!(used(runs, &[false, false, true]), [false, true, true]);
    }
}
