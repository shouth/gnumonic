// SPDX-License-Identifier: Apache-2.0
//
// Where gnumonic keeps what it writes: `.gnumonic` in the directory it is run
// in, with the sessions, and the plugins and the preload library in `cache`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub const ROOT: &str = ".gnumonic";

/// `.gnumonic` in a directory, created if it is not there.
pub fn create_root(dir: &Path) -> Result<PathBuf> {
    let root = dir.join(ROOT);
    fs::create_dir_all(&root).with_context(|| format!("cannot create {}", root.display()))?;
    // Keep it out of version control without touching the project's own
    // ignore files.
    let ignore = root.join(".gitignore");
    if !ignore.exists() {
        fs::write(&ignore, "*\n").ok();
    }
    Ok(root)
}

fn cache_override() -> Option<PathBuf> {
    let dir = PathBuf::from(env::var_os("GNUMONIC_CACHE_DIR")?);
    // The compilers may run elsewhere.
    Some(std::path::absolute(&dir).unwrap_or(dir))
}

fn current_dir() -> Result<PathBuf> {
    env::current_dir().context("cannot tell the current directory")
}

/// `$GNUMONIC_CACHE_DIR`, else `.gnumonic/cache` in the current directory.
pub fn cache_root() -> Result<PathBuf> {
    match cache_override() {
        Some(dir) => Ok(dir),
        None => Ok(current_dir()?.join(ROOT).join("cache")),
    }
}

/// The same, and what is above it, created if it is not there.
pub fn create_cache_root() -> Result<PathBuf> {
    if cache_override().is_none() {
        create_root(&current_dir()?)?;
    }
    let cache = cache_root()?;
    fs::create_dir_all(&cache).with_context(|| format!("cannot create {}", cache.display()))?;
    Ok(cache)
}

/// A path to a library that LD_PRELOAD can hold. Where the library's own path
/// cannot be written there (it has a space, say), a link to it with one that
/// can, in a directory of its own, until this is dropped.
pub struct Preload {
    pub path: PathBuf,
    link_dir: Option<PathBuf>,
}

impl Preload {
    pub fn new(library: &Path) -> Result<Self> {
        if preloadable(library) {
            return Ok(Self {
                path: library.to_path_buf(),
                link_dir: None,
            });
        }
        let runtime = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let temp = env::temp_dir();
        let places = runtime
            .into_iter()
            .chain([temp])
            .chain(["/tmp", "/var/tmp", "/dev/shm"].map(PathBuf::from))
            .filter(|place| place.is_absolute() && preloadable(place));
        for place in places {
            let Ok(dir) = private_dir(&place) else {
                continue;
            };
            let path = dir.join("libgnumonic-preload.so");
            if std::os::unix::fs::symlink(library, &path).is_ok() {
                return Ok(Self {
                    path,
                    link_dir: Some(dir),
                });
            }
            fs::remove_dir(&dir).ok();
        }
        bail!(
            "cannot measure from {}: LD_PRELOAD cannot hold its path, and no directory for a link \
             to it can be created in the temporary directories",
            library.display()
        )
    }
}

impl Drop for Preload {
    fn drop(&mut self) {
        if let Some(dir) = &self.link_dir {
            fs::remove_file(&self.path).ok();
            fs::remove_dir(dir).ok();
        }
    }
}

/// A new directory that only this user can use.
fn private_dir(place: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let dir = place.join(format!("gnumonic-{}-{nanos:x}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    Ok(dir)
}

/// Whether LD_PRELOAD can hold a path: its entries are separated by spaces and
/// colons, and the dynamic loader expands `$`.
fn preloadable(path: &Path) -> bool {
    !path
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .any(|b| b.is_ascii_whitespace() || *b == b':' || *b == b'$')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_where_ld_preload_cannot_hold_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let spaced = dir.path().join("a b");
        fs::create_dir(&spaced).unwrap();
        let library = spaced.join("x.so");
        fs::write(&library, "x").unwrap();
        let preload = Preload::new(&library).unwrap();
        let path = preload.path.clone();
        assert!(preloadable(&path), "{}", path.display());
        assert_eq!(fs::read(&path).unwrap(), b"x");
        drop(preload);
        assert!(!path.exists() && !path.parent().unwrap().exists());
        // One that it can hold is used as it is.
        let plain = dir.path().join("x.so");
        assert_eq!(Preload::new(&plain).unwrap().path, plain);
    }

    #[test]
    fn paths_that_ld_preload_cannot_hold() {
        assert!(preloadable(Path::new("/home/me/project/.gnumonic/cache")));
        for path in [
            "/home/me/my project",
            "/home/me/a:b",
            "/home/me/$x",
            "/home/me/a\tb",
        ] {
            assert!(!preloadable(Path::new(path)), "{path}");
        }
    }
}
