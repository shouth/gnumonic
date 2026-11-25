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

use crate::invocation::Invocation;

/// Directories in which build systems only run compilers for checks.
const DIRECTORIES: &[&str] = &[
    // CMake. Objects of the build go there, too, but are compiled from outside.
    "CMakeFiles",
];

/// Checks that are not in a report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct LeftOut {
    pub runs: usize,
    /// Their wall times, summed.
    pub wall_ns: u64,
}

pub fn is_check(r: &Invocation) -> bool {
    in_check_directory(Path::new(&r.process.cwd))
}

/// Takes the checks out of a session's records.
pub fn leave_out(records: &mut Vec<Invocation>) -> LeftOut {
    let mut left_out = LeftOut::default();
    records.retain(|r| {
        let check = is_check(r);
        if check {
            left_out.runs += 1;
            left_out.wall_ns += r.time.wall_ns();
        }
        !check
    });
    left_out
}

fn in_check_directory(cwd: &Path) -> bool {
    cwd.iter()
        .any(|name| DIRECTORIES.iter().any(|check| name == *check))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invocation::test_record;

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
            assert_eq!(in_check_directory(Path::new(cwd)), check, "{cwd}");
        }
    }

    #[test]
    fn what_is_left_out_is_counted() {
        let record = |cwd: &str| {
            test_record(serde_json::json!({
                "process": {"pid": 1, "ppid": 0, "cwd": cwd, "argv": []},
                "time": {"start_ns": 10, "end_ns": 17, "user_ns": 0, "sys_ns": 0},
            }))
        };
        let mut records = vec![
            record("/b/CMakeFiles/CMakeTmp"),
            record("/b"),
            record("/b/CMakeFiles/4.0/CompilerIdC"),
        ];
        let left_out = leave_out(&mut records);
        assert_eq!((left_out.runs, left_out.wall_ns), (2, 14));
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].process.cwd, "/b");
    }
}
