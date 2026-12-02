// SPDX-License-Identifier: Apache-2.0
//
// The part of a build that a report is of: the units whose source is in given
// files and directories. Only where sources are counts, so that it does not
// depend on the build system; what the units use from elsewhere is a part of
// their time.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::Serialize;

use crate::paths::{common_dir, normalize};

/// Everything, without any paths.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    paths: Vec<Place>,
    exclude: Vec<Place>,
}

/// As given on the command line.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Named {
    pub paths: Vec<String>,
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone)]
struct Place {
    given: PathBuf,
    path: PathBuf,
    /// Without symbolic links, where that is another path: which of them
    /// compilers see depends on the build.
    real: Option<PathBuf>,
}

impl Place {
    fn new(cwd: &Path, given: &Path) -> Self {
        let path = normalize(&cwd.join(given));
        let real = cwd.join(given).canonicalize().ok();
        Place {
            given: given.to_path_buf(),
            real: real.filter(|real| *real != path),
            path,
        }
    }

    fn contains(&self, path: &Path) -> bool {
        path.starts_with(&self.path) || self.real.as_ref().is_some_and(|p| path.starts_with(p))
    }
}

impl Scope {
    /// Paths are relative to `cwd`.
    pub fn new(cwd: &Path, paths: &[PathBuf], exclude: &[PathBuf]) -> Result<Self> {
        for path in paths {
            if cwd.join(path).join("session.json").is_file() {
                bail!(
                    "{0} is a session: use --session {0} (arguments are where sources are)",
                    path.display()
                );
            }
        }
        let places = |paths: &[PathBuf]| paths.iter().map(|p| Place::new(cwd, p)).collect();
        Ok(Scope {
            paths: places(paths),
            exclude: places(exclude),
        })
    }

    pub fn is_everything(&self) -> bool {
        self.paths.is_empty() && self.exclude.is_empty()
    }

    /// Whether there are paths, and not only what to leave out.
    pub fn has_paths(&self) -> bool {
        !self.paths.is_empty()
    }

    /// Whether a source is in it; one that is not known only in everything.
    pub fn has_source(&self, source: Option<&Path>) -> bool {
        match source {
            Some(source) => self.contains(source),
            None => !self.has_paths(),
        }
    }

    /// Whether an absolute, normalized path is in it.
    pub fn contains(&self, path: &Path) -> bool {
        (self.paths.is_empty() || self.paths.iter().any(|p| p.contains(path)))
            && !self.exclude.iter().any(|p| p.contains(path))
    }

    /// The paths, also to leave out, that none of the sources is in.
    pub fn without<'a>(&'a self, sources: &'a [PathBuf]) -> impl Iterator<Item = &'a Path> {
        self.paths
            .iter()
            .chain(&self.exclude)
            .filter(|place| !sources.iter().any(|s| place.contains(s)))
            .map(|place| place.given.as_path())
    }

    /// The deepest directory with all of its paths, as the compilers see them;
    /// that of the file, where one is a source.
    pub fn dir(&self, sources: &[PathBuf]) -> Option<PathBuf> {
        common_dir(self.paths.iter().map(|place| {
            let seen = |path: &Path| sources.iter().any(|s| s.starts_with(path));
            let path = match &place.real {
                Some(real) if !seen(&place.path) && seen(real) => real,
                _ => &place.path,
            };
            match path.parent() {
                Some(dir) if sources.contains(path) => dir,
                _ => path,
            }
        }))
    }

    /// The directories and files it is of, then those it leaves out (true), each
    /// as given and, where that is another path, without symbolic links.
    pub fn prefixes(&self) -> Vec<(PathBuf, bool)> {
        let of = |places: &[Place], exclude: bool| -> Vec<(PathBuf, bool)> {
            places
                .iter()
                .flat_map(|p| std::iter::once(p.path.clone()).chain(p.real.clone()))
                .map(|p| (p, exclude))
                .collect()
        };
        let mut all = of(&self.paths, false);
        all.extend(of(&self.exclude, true));
        all
    }

    pub fn named(&self) -> Option<Named> {
        let names = |places: &[Place]| -> Vec<String> {
            places
                .iter()
                .map(|p| p.given.display().to_string())
                .collect()
        };
        (!self.is_everything()).then(|| Named {
            paths: names(&self.paths),
            exclude: names(&self.exclude),
        })
    }
}

impl std::fmt::Display for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.paths.is_empty() {
            true => write!(f, "everything")?,
            false => write!(f, "{}", self.paths.join(", "))?,
        }
        if !self.exclude.is_empty() {
            write!(f, " without {}", self.exclude.join(", "))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(paths: &[&str], exclude: &[&str]) -> Scope {
        let all = |p: &[&str]| p.iter().map(PathBuf::from).collect::<Vec<_>>();
        Scope::new(Path::new("/ws/x"), &all(paths), &all(exclude)).unwrap()
    }

    #[test]
    fn sources_are_in_paths_and_not_in_excluded_ones() {
        let everything = scope(&[], &[]);
        assert!(everything.is_everything() && everything.has_source(None));
        let s = scope(&["../src/a", "/opt/b.cc"], &["../src/a/third/"]);
        for (path, inside) in [
            ("/ws/src/a/x.cc", true),
            ("/ws/src/a", true),
            ("/ws/src/ab/x.cc", false),
            ("/ws/src/a/third/x.cc", false),
            ("/opt/b.cc", true),
            ("/opt/c.cc", false),
        ] {
            assert_eq!(s.has_source(Some(Path::new(path))), inside, "{path}");
        }
        assert!(!s.has_source(None));
        let s = scope(&[], &["b"]);
        assert!(s.contains(Path::new("/a")) && !s.contains(Path::new("/ws/x/b/c")));
        assert!(s.has_source(None) && !s.is_everything());
    }

    #[test]
    fn paths_without_sources_are_told() {
        let s = scope(&["a", "b"], &["c"]);
        let sources = [PathBuf::from("/ws/x/b/b.cc")];
        let without: Vec<_> = s.without(&sources).collect();
        assert_eq!(without, [Path::new("a"), Path::new("c")]);
    }

    #[test]
    fn a_directory_with_all_paths() {
        let dir = |paths| scope(paths, &[]).dir(&["/ws/x/a/f.cc".into()]);
        assert_eq!(dir(&[]), None);
        assert_eq!(dir(&["a"]), Some("/ws/x/a".into()));
        assert_eq!(dir(&["a/f.cc"]), Some("/ws/x/a".into()));
        assert_eq!(dir(&["a", "../y"]), Some("/ws".into()));
        assert_eq!(dir(&["a", "/opt"]), None);
    }

    #[test]
    fn symbolic_links() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(dir.join("real")).unwrap();
        std::os::unix::fs::symlink("real", dir.join("link")).unwrap();
        let s = Scope::new(&dir, &["link".into()], &[]).unwrap();
        assert!(s.contains(&dir.join("link/a.cc")));
        assert!(s.contains(&dir.join("real/a.cc")));
    }

    #[test]
    fn sessions_are_not_paths() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("s")).unwrap();
        std::fs::write(tmp.path().join("s/session.json"), "{}").unwrap();
        let err = Scope::new(tmp.path(), &["s".into()], &[]).unwrap_err();
        assert!(err.to_string().contains("--session s"), "{err}");
    }
}
