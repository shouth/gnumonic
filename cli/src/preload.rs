// SPDX-License-Identifier: Apache-2.0
//
// Building the preload library and caching the result.
//
// The programs of a build load it, so it is built where they run, for the libc
// there. Any C compiler whose programs use that libc will do.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::cache::{TempDir, run_checked};
use crate::compiler::GccInstall;
use crate::dirs;

const SOURCE: &str = include_str!("../../preload/gnumonic-preload.c");
const LIBRARY: &str = "libgnumonic-preload.so";

/// The library, built by the first of the compilers that can.
pub fn build(installs: &[GccInstall]) -> Result<PathBuf> {
    let root = dirs::create_cache_root()?.join("preload");
    let mut failure = None;
    for compiler in compilers(installs) {
        let Some(key) = cache_key(&compiler) else {
            continue;
        };
        let dir = root.join(key);
        if dir.join(LIBRARY).is_file() {
            return Ok(dir.join(LIBRARY));
        }
        match build_with(&compiler, &root, &dir) {
            Ok(library) => return Ok(library),
            Err(err) => _ = failure.get_or_insert(err),
        }
    }
    Err(failure.unwrap_or_else(|| anyhow::anyhow!("no C compiler found")))
}

/// Those the build itself most likely uses first; then those of the GCC
/// installations.
fn compilers(installs: &[GccInstall]) -> Vec<PathBuf> {
    ["cc", "gcc", "c++", "g++"]
        .into_iter()
        .map(PathBuf::from)
        .chain(
            installs
                .iter()
                .filter(|i| i.is_native())
                .flat_map(|i| i.drivers.iter().cloned()),
        )
        .collect()
}

/// Changes whenever the source, the compiler or its libc does; None if it
/// cannot be run.
fn cache_key(compiler: &Path) -> Option<String> {
    let ask = |option: &str| -> Option<Vec<u8>> {
        let out = Command::new(compiler).arg(option).output().ok()?;
        out.status.success().then_some(out.stdout)
    };
    let mut hasher = Sha256::new();
    let mut feed = |data: &[u8]| {
        hasher.update((data.len() as u64).to_le_bytes());
        hasher.update(data);
    };
    feed(SOURCE.as_bytes());
    feed(compiler.as_os_str().as_encoded_bytes());
    feed(&ask("-dumpmachine")?);
    feed(&ask("-dumpversion")?);
    let libc = ask("-print-file-name=libc.so.6")?;
    feed(&libc);
    let libc = String::from_utf8_lossy(&libc).trim().to_owned();
    if let Ok(meta) = fs::metadata(libc) {
        feed(&meta.len().to_le_bytes());
        feed(&meta.mtime().to_le_bytes());
    }
    let digest = hasher.finalize();
    Some(digest[..8].iter().map(|b| format!("{b:02x}")).collect())
}

fn build_with(compiler: &Path, root: &Path, dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(root).with_context(|| format!("cannot create {}", root.display()))?;
    let work = TempDir::new(root)?;
    let source = work.path().join("gnumonic-preload.c");
    fs::write(&source, SOURCE).with_context(|| format!("cannot write {}", source.display()))?;
    let library = work.path().join(LIBRARY);
    let mut cmd = Command::new(compiler);
    cmd.args(["-std=c11", "-O2", "-fPIC", "-shared", "-fvisibility=hidden"])
        .args(["-x", "c"])
        .arg(&source)
        .arg("-o")
        .arg(&library)
        .arg("-ldl");
    run_checked(&mut cmd, "compiling the preload library")?;
    fs::remove_file(&source).ok();
    verify(&library)?;

    // Another gnumonic can have built it meanwhile.
    work.persist(dir).or_else(|err| match dir.join(LIBRARY) {
        library if library.is_file() => Ok(()),
        _ => Err(err),
    })?;
    Ok(dir.join(LIBRARY))
}

/// The dynamic loader takes the library: what it does not, it complains about
/// or fails.
fn verify(library: &Path) -> Result<()> {
    let preload = dirs::Preload::new(library)?;
    let out = Command::new("/bin/sh")
        .args(["-c", ":"])
        .env("LD_PRELOAD", &preload.path)
        .env("LC_ALL", "C")
        .output()
        .context("cannot run /bin/sh")?;
    if !out.status.success() || !out.stderr.is_empty() {
        bail!(
            "the preload library does not load here: {}",
            String::from_utf8_lossy(&out.stderr).trim_end()
        );
    }
    Ok(())
}
