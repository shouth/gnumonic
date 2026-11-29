// SPDX-License-Identifier: Apache-2.0
//
// How paths are shown, and what they are: of the project, or not files at all.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use crate::scope::Scope;

/// Lexically resolve "." and ".." (the files may no longer exist).
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The deepest directory that contains all of them; None when that is the root.
pub fn common_dir<'a>(dirs: impl Iterator<Item = &'a Path>) -> Option<PathBuf> {
    let common = |a: PathBuf, b: &Path| {
        let both = a.components().zip(b.components());
        both.take_while(|(a, b)| a == b).map(|(a, _)| a).collect()
    };
    let mut dirs = dirs;
    let first = dirs.next()?.to_path_buf();
    Some(dirs.fold(first, common)).filter(|dir| dir.components().count() > 1)
}

/// The directory of a build's sources, which a project is below; None when
/// they share no directory that tells something.
pub fn sources_root<'a>(sources: impl Iterator<Item = &'a Path>) -> Option<PathBuf> {
    // A directory in the root tells nothing.
    common_dir(sources.filter_map(Path::parent)).filter(|dir| dir.components().count() > 2)
}

/// The source of a compiler run, absolute.
pub fn source_path(compiler_cwd: &str, main_input: Option<&str>) -> Option<PathBuf> {
    let input = main_input.filter(|s| !s.is_empty())?;
    Some(normalize(&Path::new(compiler_cwd).join(input)))
}

/// What a report is of: which files are the project's, and the directory that
/// paths are shown relative to.
#[derive(Debug, Clone, Default)]
pub struct Project {
    root: PathBuf,
    scope: Scope,
    files: HashSet<PathBuf>,
}

impl Project {
    pub fn new(root: &Path, scope: Scope) -> Self {
        Project {
            root: normalize(root),
            scope,
            files: HashSet::new(),
        }
    }

    /// With files that are the project's wherever they are.
    pub fn with(mut self, files: impl Iterator<Item = PathBuf>) -> Self {
        self.files.extend(files);
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A path as seen by a compiler (relative to its cwd), normalized and shown
    /// relative to the root when it lies below it.
    pub fn display(&self, compiler_cwd: &str, path: &str) -> String {
        let normalized = normalize(&Path::new(compiler_cwd).join(path));
        normalized
            .strip_prefix(&self.root)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| normalized.display().to_string())
    }

    /// Whether a path as shown is of the project: in the paths the report is
    /// of, or, without any, below the root.
    pub fn contains(&self, shown: &str) -> bool {
        if self.scope.is_everything() {
            return !Path::new(shown).is_absolute();
        }
        let path = self.root.join(shown);
        let in_scope =
            self.scope.contains(&path) && (self.scope.has_paths() || path.starts_with(&self.root));
        in_scope || self.files.contains(&path)
    }
}

/// What GCC calls a file that is not one: "<command-line>", "<built-in>".
pub fn is_pseudo_file(path: &str) -> bool {
    path.starts_with('<')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_the_project() {
        let project = Project::new(Path::new("/p/x/.."), Scope::default());
        assert_eq!(project.display("/p/b", "../a.h"), "a.h");
        assert_eq!(project.display("/p/b", "/usr/a.h"), "/usr/a.h");
        assert!(project.contains("a.h") && !project.contains("/usr/a.h"));

        // Below the root, but not in the paths; and the other way around.
        let paths = ["src/a".into(), "/opt/b".into()];
        let scope = Scope::new(Path::new("/p"), &paths, &["src/a/third".into()]).unwrap();
        let made = std::iter::once("/p/build/pch.h".into());
        let project = Project::new(Path::new("/p"), scope).with(made);
        assert_eq!(project.display("/p/b", "../src/c/c.h"), "src/c/c.h");
        for (shown, inside) in [
            ("src/a/a.h", true),
            ("src/a/third/t.h", false),
            ("src/c/c.h", false),
            ("install/a/a.h", false),
            ("build/pch.h", true),
            ("build/x.h", false),
            ("/opt/b/b.h", true),
        ] {
            assert_eq!(project.contains(shown), inside, "{shown}");
        }

        let scope = Scope::new(Path::new("/p"), &[], &["third".into()]).unwrap();
        let project = Project::new(Path::new("/p"), scope);
        assert!(project.contains("a.h") && !project.contains("third/a.h"));
        assert!(!project.contains("/usr/a.h"));
    }
}
