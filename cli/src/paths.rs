// SPDX-License-Identifier: Apache-2.0
//
// How paths are shown, and what they are: of the project, or not files at all.

use std::path::{Component, Path, PathBuf};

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

/// A path as seen by a compiler (relative to its cwd), normalized and shown
/// relative to the project root when it lies below it.
pub fn display_path(compiler_cwd: &str, path: &str, root: &Path) -> String {
    let normalized = normalize(&Path::new(compiler_cwd).join(path));
    normalized
        .strip_prefix(normalize(root))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| normalized.display().to_string())
}

/// Whether a path as shown is below the project's root.
pub fn in_project(shown: &str) -> bool {
    !Path::new(shown).is_absolute()
}

/// What GCC calls a file that is not one: "<command-line>", "<built-in>".
pub fn is_pseudo_file(path: &str) -> bool {
    path.starts_with('<')
}
