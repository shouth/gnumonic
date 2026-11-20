// SPDX-License-Identifier: Apache-2.0
//
// Building the gnumonic plugin for a GCC installation and caching the result.
//
// A GCC plugin only works with the exact GCC build whose headers it was
// compiled against, so each installation gets its own build, identified by a
// key derived from the installation and the embedded plugin source.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::compiler::GccInstall;
use crate::embedded;

/// File name of the built plugin. It must not contain '-': GCC splits
/// `-fplugin-arg-<name>-<key>` at the first '-' after the plugin name.
pub const PLUGIN_FILE: &str = "gnumonic.so";
const META_FILE: &str = "meta.json";

/// Metadata stored next to a built plugin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginMeta {
    pub gnumonic_version: String,
    pub gcc_version: String,
    pub target: String,
    pub cc1: Option<PathBuf>,
    pub cc1plus: Option<PathBuf>,
    pub plugin_dir: PathBuf,
    pub built_with: PathBuf,
}

/// A plugin build in the cache.
#[derive(Debug, Clone)]
pub struct CachedPlugin {
    pub dir: PathBuf,
    pub meta: PluginMeta,
}

impl CachedPlugin {
    pub fn plugin_path(&self) -> PathBuf {
        self.dir.join(PLUGIN_FILE)
    }
}

/// `$GNUMONIC_CACHE_DIR`, else `$XDG_CACHE_HOME/gnumonic`, else `~/.cache/gnumonic`.
pub fn cache_root() -> Result<PathBuf> {
    if let Some(dir) = env::var_os("GNUMONIC_CACHE_DIR") {
        return Ok(PathBuf::from(dir));
    }
    if let Some(dir) = env::var_os("XDG_CACHE_HOME").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir).join("gnumonic"));
    }
    let home = env::var_os("HOME").context("cannot locate cache directory: HOME is not set")?;
    Ok(PathBuf::from(home).join(".cache/gnumonic"))
}

fn plugins_dir() -> Result<PathBuf> {
    Ok(cache_root()?.join("plugins"))
}

/// Cache key: changes whenever the installation or the plugin source changes.
fn cache_key(install: &GccInstall, plugin_dir: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut feed = |label: &str, data: &[u8]| {
        hasher.update(label.as_bytes());
        hasher.update((data.len() as u64).to_le_bytes());
        hasher.update(data);
    };
    feed("gnumonic", env!("CARGO_PKG_VERSION").as_bytes());
    for (name, contents) in embedded::PLUGIN_SOURCES {
        feed(name, contents.as_bytes());
    }
    feed("version", install.version.as_bytes());
    feed("target", install.target.as_bytes());
    for prog in [&install.cc1, &install.cc1plus].into_iter().flatten() {
        feed("prog", prog.as_os_str().as_encoded_bytes());
    }
    feed("plugin_dir", plugin_dir.as_os_str().as_encoded_bytes());
    let version_header = plugin_dir.join("include/plugin-version.h");
    let header = fs::read(&version_header)
        .with_context(|| format!("cannot read {}", version_header.display()))?;
    feed("plugin-version.h", &header);

    let digest = hasher.finalize();
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{}-{}-{}", install.version, install.target, hex))
}

/// The cached plugin for an installation, if it has been built.
pub fn lookup(install: &GccInstall) -> Result<Option<CachedPlugin>> {
    let Some(plugin_dir) = &install.plugin_dir else {
        return Ok(None);
    };
    if !install.plugin_headers {
        return Ok(None);
    }
    let dir = plugins_dir()?.join(cache_key(install, plugin_dir)?);
    read_cached(&dir)
}

fn read_cached(dir: &Path) -> Result<Option<CachedPlugin>> {
    if !dir.join(PLUGIN_FILE).is_file() {
        return Ok(None);
    }
    let meta_path = dir.join(META_FILE);
    let meta: PluginMeta = serde_json::from_slice(
        &fs::read(&meta_path).with_context(|| format!("cannot read {}", meta_path.display()))?,
    )
    .with_context(|| format!("invalid {}", meta_path.display()))?;
    Ok(Some(CachedPlugin {
        dir: dir.to_path_buf(),
        meta,
    }))
}

/// Options for [`build`].
#[derive(Debug, Default)]
pub struct BuildOptions {
    /// C++ compiler for cross installations (default: `g++` on PATH).
    pub host_cxx: Option<PathBuf>,
    /// Rebuild even if a cached build exists.
    pub force: bool,
}

/// Build (or reuse) the plugin for an installation, verify that it loads, and
/// store it in the cache.
pub fn build(install: &GccInstall, options: &BuildOptions) -> Result<CachedPlugin> {
    let plugin_dir = install
        .plugin_dir
        .as_ref()
        .context("GCC has no plugin directory (built without plugin support?)")?;
    if !install.plugin_headers {
        bail!(
            "plugin headers are not installed in {} (install the plugin development package, e.g. gcc-{}-plugin-dev)",
            plugin_dir.display(),
            install.version.split('.').next().unwrap_or("N")
        );
    }

    let root = plugins_dir()?;
    let final_dir = root.join(cache_key(install, plugin_dir)?);
    if !options.force
        && let Some(cached) = read_cached(&final_dir)?
    {
        return Ok(cached);
    }

    let cxx = plugin_compiler(install, options)?;
    // Keep bare names (looked up on PATH) as they are; anchor relative paths.
    let cxx = if cxx.components().count() > 1 {
        std::path::absolute(&cxx).unwrap_or(cxx)
    } else {
        cxx
    };
    fs::create_dir_all(&root).with_context(|| format!("cannot create {}", root.display()))?;
    let work = TempDir::new(&root)?;

    let mut sources = Vec::new();
    for (name, contents) in embedded::PLUGIN_SOURCES {
        let path = work.path().join(name);
        fs::write(&path, contents).with_context(|| format!("cannot write {}", path.display()))?;
        if name.ends_with(".cc") {
            sources.push(path);
        }
    }

    let output = work.path().join(PLUGIN_FILE);
    let mut cmd = Command::new(&cxx);
    cmd.arg(plugin_std_flag(&install.version))
        .args(["-shared", "-fPIC", "-fno-rtti", "-fno-exceptions", "-O2"])
        .arg(format!("-I{}", plugin_dir.join("include").display()))
        .args(&sources)
        .arg("-o")
        .arg(&output);
    run_checked(&mut cmd, "compiling the plugin")?;

    verify(install, &output, work.path())?;

    let meta = PluginMeta {
        gnumonic_version: env!("CARGO_PKG_VERSION").to_owned(),
        gcc_version: install.version.clone(),
        target: install.target.clone(),
        cc1: install.cc1.clone(),
        cc1plus: install.cc1plus.clone(),
        plugin_dir: plugin_dir.clone(),
        built_with: cxx,
    };
    fs::write(
        work.path().join(META_FILE),
        serde_json::to_vec_pretty(&meta)?,
    )?;
    for (name, _) in embedded::PLUGIN_SOURCES {
        fs::remove_file(work.path().join(name)).ok();
    }

    if final_dir.exists() {
        fs::remove_dir_all(&final_dir)
            .with_context(|| format!("cannot replace {}", final_dir.display()))?;
    }
    work.persist(&final_dir)?;
    Ok(CachedPlugin {
        dir: final_dir,
        meta,
    })
}

/// The C++ dialect GCC itself requires to be built with (C++11 for GCC 11-14,
/// C++14 from GCC 15). Its plugin headers are guaranteed to compile in that
/// mode, and requiring no more keeps old host compilers usable for cross
/// compilers. The plugin source is written in C++11.
fn plugin_std_flag(gcc_version: &str) -> &'static str {
    let major: u32 = gcc_version
        .split('.')
        .next()
        .and_then(|m| m.parse().ok())
        .unwrap_or(0);
    if major >= 15 {
        "-std=gnu++14"
    } else {
        "-std=gnu++11"
    }
}

/// The compiler used to build the plugin. Native installations use their own
/// C++ driver so that the plugin matches the C++ ABI of cc1. Cross compilers
/// produce target code, but the plugin is loaded into a cc1 that runs on the
/// host, so a host C++ compiler is used instead.
fn plugin_compiler(install: &GccInstall, options: &BuildOptions) -> Result<PathBuf> {
    if !install.is_native() {
        return Ok(options
            .host_cxx
            .clone()
            .unwrap_or_else(|| PathBuf::from("g++")));
    }
    if let Some(cxx) = &options.host_cxx {
        return Ok(cxx.clone());
    }
    install
        .cxx_driver()
        .context("no C++ driver (g++) found for this GCC installation; pass --host-cxx")
}

/// Load the plugin into each compiler proper with an empty input.
fn verify(install: &GccInstall, plugin: &Path, work: &Path) -> Result<()> {
    let driver = install
        .cxx_driver()
        .or_else(|| install.drivers.first().cloned())
        .context("no driver to verify the plugin with")?;
    let out = work.join("verify");
    for (lang, prog) in [("c", &install.cc1), ("c++", &install.cc1plus)] {
        if prog.is_none() {
            continue;
        }
        let mut cmd = Command::new(&driver);
        cmd.arg(format!("-fplugin={}", plugin.display()))
            .arg(format!("-fplugin-arg-gnumonic-out={}", out.display()))
            .args(["-fsyntax-only", "-x", lang, "-"])
            .stdin(Stdio::null());
        run_checked(&mut cmd, &format!("verifying the plugin with {lang}"))?;
    }
    let produced = fs::read_dir(out.join("inv"))
        .map(|d| d.count())
        .unwrap_or(0);
    if produced == 0 {
        bail!("the plugin loaded but produced no measurement data");
    }
    fs::remove_dir_all(&out).ok();
    Ok(())
}

fn run_checked(cmd: &mut Command, what: &str) -> Result<()> {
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
struct TempDir {
    path: Option<PathBuf>,
}

impl TempDir {
    fn new(parent: &Path) -> Result<Self> {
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

    fn path(&self) -> &Path {
        self.path
            .as_deref()
            .expect("temporary directory already persisted")
    }

    fn persist(mut self, dest: &Path) -> Result<()> {
        let path = self
            .path
            .take()
            .expect("temporary directory already persisted");
        if let Err(e) = fs::rename(&path, dest) {
            fs::remove_dir_all(&path).ok();
            return Err(e).with_context(|| format!("cannot move plugin into {}", dest.display()));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn std_flag_follows_gcc_build_requirement() {
        assert_eq!(plugin_std_flag("13.3.0"), "-std=gnu++11");
        assert_eq!(plugin_std_flag("14.3.0"), "-std=gnu++11");
        assert_eq!(plugin_std_flag("15.2.0"), "-std=gnu++14");
        assert_eq!(plugin_std_flag("16.2.0"), "-std=gnu++14");
    }
}
