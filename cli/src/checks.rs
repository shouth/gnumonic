// SPDX-License-Identifier: Apache-2.0
//
// Compiler runs of a build system that finds out about the compiler and the
// system (whether a header exists, what an option does), not of the project.
// They would come up among its units, and some compile sources of the build
// system, far from the project's, so that its directory cannot be told.
//
// They are told by the directory the compiler runs in, which the build system
// makes for them. Their sources do not tell: one can be the project's, and what
// is made for the build itself (precompiled headers, unity sources) is beside
// them. The names below are all that is known here about build systems;
// elsewhere a run is a check or not.

use std::path::Path;

/// Directories in which build systems only run compilers for checks.
const DIRECTORIES: &[&str] = &[
    // CMake. Objects of the build go there, too, but are compiled from outside.
    "CMakeFiles",
];

/// Whether a compiler that ran in a directory did so for a check.
pub fn is_check(cwd: &str) -> bool {
    Path::new(cwd)
        .iter()
        .any(|name| DIRECTORIES.iter().any(|check| name == *check))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_of_cmake() {
        for (cwd, check) in [
            ("/b/CMakeFiles/4.5.1/CompilerIdCXX", true),
            ("/b/CMakeFiles/CMakeScratch/TryCompile-KTf7eG", true),
            // A project of several directories.
            ("/b/CMakeFiles/CMakeScratch/TryCompile-KTf7eG/sub", true),
            ("/b/tc/CMakeFiles/CMakeTmp", true),
            ("/b/CMakeFiles/_CMakeLTOTest-CXX/bin", true),
            // Of another project that is built along.
            ("/b/_deps/x-build/CMakeFiles/CMakeTmp", true),
            ("/b", false),
            ("/b/src/sub", false),
            ("/src/CMakeFiles2", false),
            ("/src/CompilerIdCXX", false),
            ("", false),
        ] {
            assert_eq!(is_check(cwd), check, "{cwd}");
        }
    }
}
