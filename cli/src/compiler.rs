// SPDX-License-Identifier: Apache-2.0
//
// Discovery and probing of GCC installations.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// One GCC installation, identified by its plugin directory (which is unique
/// per version and target). Several drivers (gcc, g++, cc, gcc-13, ...) may
/// resolve to the same installation.
#[derive(Debug, Clone)]
pub struct GccInstall {
    /// Drivers found for this installation, as given or found on PATH.
    pub drivers: Vec<PathBuf>,
    /// Output of `-dumpfullversion`, e.g. "13.3.0".
    pub version: String,
    /// Output of `-dumpmachine`, e.g. "x86_64-linux-gnu".
    pub target: String,
    /// Compiler proper for C, if installed.
    pub cc1: Option<PathBuf>,
    /// Compiler proper for C++, if installed.
    pub cc1plus: Option<PathBuf>,
    /// Output of `-print-file-name=plugin`, if it is a directory.
    pub plugin_dir: Option<PathBuf>,
    /// Whether `<plugin_dir>/include/gcc-plugin.h` exists.
    pub plugin_headers: bool,
}

impl GccInstall {
    /// Whether the compiler targets the host architecture. For cross compilers
    /// the plugin must be built with a host C++ compiler, since it is loaded into a
    /// cc1 that runs on the host.
    pub fn is_native(&self) -> bool {
        self.target.split('-').next() == Some(env::consts::ARCH)
    }

    /// A C++ driver (g++ / c++) of this installation: one that was found, or
    /// the sibling of a C driver (`gcc-13` -> `g++-13`) if it belongs to the
    /// same installation.
    pub fn cxx_driver(&self) -> Option<PathBuf> {
        let is_cxx = |p: &Path| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.contains("g++") || n.contains("c++"))
        };
        // Prefer real drivers over wrappers (ccache) for building the plugin.
        let mut candidates: Vec<&PathBuf> = self.drivers.iter().filter(|d| is_cxx(d)).collect();
        candidates.sort_by_key(|d| !is_direct_driver(d));
        if let Some(found) = candidates.first() {
            return Some((*found).clone());
        }
        for driver in &self.drivers {
            let Some(name) = driver.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(pos) = name.rfind("gcc") else {
                continue;
            };
            let sibling = driver.with_file_name(format!("{}g++{}", &name[..pos], &name[pos + 3..]));
            if sibling.is_file() && probe(&sibling).is_some_and(|i| i.plugin_dir == self.plugin_dir)
            {
                return Some(sibling);
            }
        }
        None
    }
}

/// Probe a compiler driver. Returns `None` if it is not a usable GCC driver
/// (e.g. clang installed as `cc`).
pub fn probe(driver: &Path) -> Option<GccInstall> {
    let version = query(driver, "-dumpfullversion")?;
    let target = query(driver, "-dumpmachine")?;
    let cc1 = prog_path(driver, "cc1");
    let cc1plus = prog_path(driver, "cc1plus");
    if cc1.is_none() && cc1plus.is_none() {
        return None;
    }
    let plugin_dir = query(driver, "-print-file-name=plugin")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .map(|p| fs::canonicalize(&p).unwrap_or(p));
    let plugin_headers = plugin_dir
        .as_ref()
        .is_some_and(|d| d.join("include/gcc-plugin.h").is_file());
    Some(GccInstall {
        drivers: vec![driver.to_path_buf()],
        version,
        target,
        cc1,
        cc1plus,
        plugin_dir,
        plugin_headers,
    })
}

/// Probe the given drivers plus every GCC-like driver on PATH, merging drivers
/// that belong to the same installation.
pub fn discover(extra: &[PathBuf]) -> Vec<GccInstall> {
    let mut seen = Vec::<PathBuf>::new();
    let mut installs = BTreeMap::<String, GccInstall>::new();

    for driver in extra.iter().cloned().chain(drivers_on_path()) {
        let Some(identity) = driver_identity(&driver) else {
            continue;
        };
        if seen.contains(&identity) {
            // Same binary under another name: record the alias only.
            if let Some(install) = installs.values_mut().find(|i| {
                i.drivers
                    .iter()
                    .any(|d| driver_identity(d).as_ref() == Some(&identity))
            }) && !install.drivers.contains(&driver)
            {
                install.drivers.push(driver);
            }
            continue;
        }
        seen.push(identity);

        let Some(found) = probe(&driver) else {
            continue;
        };
        let key = install_key(&found);
        match installs.get_mut(&key) {
            Some(install) => install.drivers.push(driver),
            None => {
                installs.insert(key, found);
            }
        }
    }
    installs.into_values().collect()
}

/// What identifies a driver for de-duplication: the file it resolves to, so
/// that `gcc` and `x86_64-linux-gnu-gcc-13` are probed once. Wrappers that
/// pick the compiler by the name they are invoked as (ccache's masquerade
/// links: `g++-13` and `g++-14` both resolve to `ccache`) are identified by
/// their own path instead.
fn driver_identity(driver: &Path) -> Option<PathBuf> {
    let real = fs::canonicalize(driver).ok()?;
    if real.file_name().is_some_and(is_driver_name) {
        Some(real)
    } else {
        Some(driver.to_path_buf())
    }
}

/// Whether the driver is a compiler driver itself rather than a link to a
/// wrapper such as ccache.
pub fn is_direct_driver(driver: &Path) -> bool {
    fs::canonicalize(driver)
        .ok()
        .and_then(|real| real.file_name().map(is_driver_name))
        .unwrap_or(false)
}

fn install_key(install: &GccInstall) -> String {
    match &install.plugin_dir {
        Some(dir) => dir.display().to_string(),
        None => format!("{}-{}", install.target, install.version),
    }
}

/// Executables on PATH whose name looks like a GCC driver:
/// `[<triple>-](gcc|g++|cc|c++)[-<version>]`.
fn drivers_on_path() -> Vec<PathBuf> {
    let Some(path) = env::var_os("PATH") else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut seen_dirs = Vec::new();
    for dir in env::split_paths(&path) {
        // Skip aliases of directories already scanned (e.g. /bin -> /usr/bin).
        match fs::canonicalize(&dir) {
            Ok(real) if seen_dirs.contains(&real) => continue,
            Ok(real) => seen_dirs.push(real),
            Err(_) => continue,
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<_> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .filter(|n| is_driver_name(n))
            .collect();
        names.sort();
        for name in names {
            let candidate = dir.join(name);
            if is_executable(&candidate) && !result.contains(&candidate) {
                result.push(candidate);
            }
        }
    }
    result
}

fn is_driver_name(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    // Strip a trailing "-<version>" such as "-13" or "-14.2".
    let base = match name.rsplit_once('-') {
        Some((head, ver))
            if !ver.is_empty() && ver.chars().all(|c| c.is_ascii_digit() || c == '.') =>
        {
            head
        }
        _ => name,
    };
    // POSIX wrapper scripts around gcc, not drivers in their own right.
    if base == "c89-gcc" || base == "c99-gcc" {
        return false;
    }
    ["gcc", "g++", "cc", "c++"]
        .iter()
        .any(|d| base == *d || base.ends_with(&format!("-{d}")))
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn query(driver: &Path, flag: &str) -> Option<String> {
    let output = Command::new(driver)
        .arg(flag)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// `-print-prog-name=<prog>` prints the bare name when the program is not
/// installed, so only accept absolute paths that exist.
fn prog_path(driver: &Path, prog: &str) -> Option<PathBuf> {
    let path = PathBuf::from(query(driver, &format!("-print-prog-name={prog}"))?);
    (path.is_absolute() && path.is_file()).then(|| fs::canonicalize(&path).unwrap_or(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_names() {
        for name in [
            "gcc",
            "g++",
            "cc",
            "c++",
            "gcc-13",
            "g++-14",
            "x86_64-linux-gnu-gcc",
            "x86_64-linux-gnu-g++-13",
            "aarch64-linux-gnu-gcc-13.2",
        ] {
            assert!(is_driver_name(OsStr::new(name)), "{name}");
        }
        for name in [
            "gcc-ar",
            "gcc-nm-13",
            "x86_64-linux-gnu-gcc-ranlib-13",
            "c++filt",
            "clang++",
            "gccgo",
            "occ",
            "gcc-",
            "c89-gcc",
            "c99-gcc",
        ] {
            assert!(!is_driver_name(OsStr::new(name)), "{name}");
        }
    }
}
