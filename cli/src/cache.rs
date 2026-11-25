// SPDX-License-Identifier: Apache-2.0
//
// What is built into the cache: the plugins and the preload library.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Runs a command, and tells what it printed when it fails.
pub fn run_checked(cmd: &mut Command, what: &str) -> Result<()> {
    let output = cmd
        .output()
        .with_context(|| format!("{what}: cannot run {:?}", cmd.get_program()))?;
    if !output.status.success() {
        let mut message = format!("{what} failed ({})", output.status);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.trim().is_empty() {
            message.push_str(":\n");
            message.push_str(stderr.trim_end());
        }
        bail!(message);
    }
    Ok(())
}

/// A uniquely named directory inside the cache, removed unless persisted.
/// Built in the cache so that the final rename stays on one file system.
pub struct TempDir {
    path: Option<PathBuf>,
}

impl TempDir {
    pub fn new(parent: &Path) -> Result<Self> {
        for attempt in 0..100u32 {
            let path = parent.join(format!(".tmp-{}-{attempt}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path: Some(path) }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(e).with_context(|| format!("cannot create {}", path.display()));
                }
            }
        }
        bail!(
            "cannot create a temporary directory in {}",
            parent.display()
        )
    }

    pub fn path(&self) -> &Path {
        self.path
            .as_deref()
            .expect("temporary directory already persisted")
    }

    pub fn persist(mut self, dest: &Path) -> Result<()> {
        let path = self
            .path
            .take()
            .expect("temporary directory already persisted");
        if let Err(e) = fs::rename(&path, dest) {
            fs::remove_dir_all(&path).ok();
            return Err(e).with_context(|| format!("cannot move into {}", dest.display()));
        }
        Ok(())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            fs::remove_dir_all(path).ok();
        }
    }
}
