// SPDX-License-Identifier: Apache-2.0
//
// End-to-end tests of `gnumonic <build-command>`: transparency of the wrapped
// command and capture of compiler runs started in different ways.
//
// Compiler tests use GNUMONIC_TEST_COMPILERS / GNUMONIC_TEST_REQUIRE like
// plugin_e2e.rs.

use std::env;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gnumonic::invocation::Invocation;

fn gnumonic(cache: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_gnumonic"));
    cmd.env("GNUMONIC_CACHE_DIR", cache);
    cmd
}

fn run(cmd: &mut Command) -> Output {
    cmd.output()
        .unwrap_or_else(|e| panic!("cannot run {cmd:?}: {e}"))
}

fn records(session: &Path) -> Vec<Invocation> {
    let (_, mut result, _) = gnumonic::summary::load(session).unwrap();
    result.sort_by(|a, b| a.unit.main_input.cmp(&b.unit.main_input));
    result
}

fn session_json(session: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(session.join("session.json")).unwrap()).unwrap()
}

#[test]
fn exit_status_is_transparent() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");

    let out = run(gnumonic(&cache).current_dir(tmp.path()).args([
        "--out",
        "s1",
        "sh",
        "-c",
        "echo out; echo err >&2; exit 42",
    ]));
    assert_eq!(out.status.code(), Some(42));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "out\n");
    // gnumonic's own notes are prefixed; the build's stderr is unchanged.
    let build_stderr: Vec<_> = String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter(|l| !l.starts_with("gnumonic: "))
        .map(str::to_owned)
        .collect();
    assert_eq!(build_stderr, ["err"]);
    assert_eq!(session_json(&tmp.path().join("s1"))["exit"]["code"], 42);

    let out = run(gnumonic(&cache).current_dir(tmp.path()).args([
        "--out",
        "s2",
        "sh",
        "-c",
        "kill -TERM $$",
    ]));
    assert_eq!(out.status.signal(), Some(libc::SIGTERM));
    assert_eq!(
        session_json(&tmp.path().join("s2"))["exit"]["signal"],
        libc::SIGTERM
    );

    let out = run(gnumonic(&cache).current_dir(tmp.path()).args([
        "--out",
        "s3",
        "gnumonic-no-such-command",
    ]));
    assert_eq!(out.status.code(), Some(127));
    assert!(!tmp.path().join("s3").exists());
}

#[test]
fn environment_is_preserved() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(gnumonic(&tmp.path().join("cache"))
        .current_dir(tmp.path())
        .env("GNUMONIC_TEST_MARKER", "kept")
        .env("LD_PRELOAD", "")
        .args([
            "--out",
            "s",
            "sh",
            "-c",
            "echo $GNUMONIC_TEST_MARKER; echo $LD_PRELOAD",
        ]));
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut lines = stdout.lines();
    assert_eq!(lines.next(), Some("kept"));
    let preload = lines.next().unwrap();
    assert!(preload.ends_with("libgnumonic-preload.so"), "{preload}");
}

fn compilers() -> Vec<PathBuf> {
    env::var("GNUMONIC_TEST_COMPILERS")
        .unwrap_or_else(|_| "g++".to_owned())
        .split(':')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn resolve(cxx: &Path) -> Option<PathBuf> {
    if cxx.components().count() > 1 {
        return Some(cxx.to_path_buf());
    }
    env::split_paths(&env::var_os("PATH")?)
        .map(|d| d.join(cxx))
        .find(|p| p.is_file())
}

fn has_plugin_headers(cxx: &Path) -> bool {
    let out = Command::new(cxx)
        .arg("-print-file-name=plugin")
        .output()
        .unwrap();
    Path::new(String::from_utf8_lossy(&out.stdout).trim())
        .join("include/gcc-plugin.h")
        .is_file()
}

/// HTML report; with node available, its totals are checked against the text
/// report's, and with the page's packages its pages are rendered.
fn check_html(dir: &Path, summary: &[u8]) {
    let html = run(gnumonic(&dir.join("cache"))
        .current_dir(dir)
        .args(["report", "--html", "--", "session"]));
    assert!(
        html.status.success(),
        "{}",
        String::from_utf8_lossy(&html.stderr)
    );
    let page = dir.join("session/report.html");
    assert!(page.is_file());
    if let Some(node) = resolve(Path::new("node")) {
        fs::write(dir.join("summary.json"), summary).unwrap();
        let checked = run(Command::new(node)
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/html/check.mjs"))
            .arg(&page)
            .arg(dir.join("summary.json")));
        assert!(
            checked.status.success(),
            "{}{}",
            String::from_utf8_lossy(&checked.stdout),
            String::from_utf8_lossy(&checked.stderr)
        );
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../web");
        if web.join("node_modules").is_dir() {
            let rendered = run(Command::new("node")
                .arg(web.join("scripts/render.mjs"))
                .arg(&page));
            assert!(
                rendered.status.success(),
                "{}{}",
                String::from_utf8_lossy(&rendered.stdout),
                String::from_utf8_lossy(&rendered.stderr)
            );
        } else {
            eprintln!("skipping rendering the pages: run `npm ci` in web/");
        }
    } else {
        eprintln!("skipping the HTML check: node not installed");
    }
}

/// Compilers started by absolute path, through a symlink with another name,
/// and by relative path are all captured; preprocessing-only runs are not;
/// objects are identical to a build without gnumonic.
fn check_capture(cxx: &Path) {
    let cxx = fs::canonicalize(cxx).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for name in ["a", "b", "c"] {
        fs::write(
            dir.join(format!("{name}.cc")),
            format!(
                "#include <vector>\nint {name}() {{ std::vector<int> v(3); return v.size(); }}\n"
            ),
        )
        .unwrap();
    }
    symlink(&cxx, dir.join("my-cxx")).unwrap();
    let rel = pathdiff(&cxx, dir);

    let script = format!(
        "set -e\n\
         '{abs}' -O2 -c a.cc -o a.o\n\
         ./my-cxx -O2 -c b.cc -o b.o\n\
         '{rel}' -O2 -c c.cc -o c.o\n\
         '{abs}' -E a.cc -o a.ii\n",
        abs = cxx.display(),
        rel = rel.display()
    );
    let out = run(gnumonic(&dir.join("cache"))
        .current_dir(dir)
        .args(["--out", "session", "--compiler"])
        .arg(&cxx)
        .args(["sh", "-c", &script]));
    assert!(
        out.status.success(),
        "{}: build failed:\n{}",
        cxx.display(),
        String::from_utf8_lossy(&out.stderr)
    );

    let recs = records(&dir.join("session"));
    let inputs: Vec<_> = recs
        .iter()
        .map(|r| r.unit.main_input.clone().unwrap_or_default())
        .collect();
    assert_eq!(inputs, ["a.cc", "b.cc", "c.cc"], "{}", cxx.display());

    // Every function's optimization time is recorded pass by pass, and the
    // parts add up to it exactly.
    for r in &recs {
        let mut with_passes = 0;
        for f in r.functions.iter() {
            let sum: u64 = f.pass_times.iter().map(|&(_, ns)| ns).sum();
            assert_eq!(sum, f.passes_ns, "{}: {}", cxx.display(), f.name);
            assert!(f.pass_times.iter().all(|&(p, _)| p < r.passes.len()));
            with_passes += usize::from(!f.pass_times.is_empty());
        }
        assert!(with_passes > 0, "{}: no pass times", cxx.display());

        // Passes are pipeline instances, each after the one it is nested in.
        for (i, p) in r.passes.iter().enumerate() {
            assert!(
                p.parent < i as i64,
                "{}: {} nested in a later pass",
                cxx.display(),
                p.name
            );
        }
        assert!(
            r.passes.iter().any(|p| p.parent >= 0),
            "{}: no nesting",
            cxx.display()
        );
        let names: std::collections::HashSet<_> = r.passes.iter().map(|p| &p.name).collect();
        assert!(
            names.len() < r.passes.len(),
            "{}: one entry per name",
            cxx.display()
        );

        // Every #include directive is listed, those that read a file with
        // the node they entered.
        let inc = r.includes.as_ref().expect("includes recorded");
        assert!(
            !inc.directives.is_empty(),
            "{}: no directives",
            cxx.display()
        );
        for (includer, _, name, _, _, target) in &inc.directives {
            assert!(
                *includer < inc.nodes.len() as i64,
                "{}: {name}",
                cxx.display()
            );
            assert!(
                *target < inc.nodes.len() as i64,
                "{}: {name}",
                cxx.display()
            );
        }
        // The file of every directive is known, also of those that read
        // nothing.
        for (d, file) in inc.directives.iter().zip(&inc.directive_files) {
            assert!(*file >= 0, "{}: {d:?}", cxx.display());
        }
        assert_eq!(inc.directives.len(), inc.directive_files.len());
        // The source's #include <vector> is recorded with what it read.
        let vector: Vec<_> = inc.directives.iter().filter(|d| d.2 == "vector").collect();
        assert!(vector.iter().any(|d| d.5 >= 0), "{}", cxx.display());

        // gnumonic's own time, by phase and by what for, is the same time.
        let by_phase: u64 = r.own.phases.iter().sum();
        let by_hook: u64 = r.own.hooks.iter().map(|h| h.2).sum();
        assert_eq!(by_phase, by_hook, "{}", cxx.display());
        assert!(by_hook > 0, "{}", cxx.display());
        for ((phase, own), (_, all)) in r.own_by_phase().iter().zip(r.phases()) {
            assert!(*own <= all, "{}: {phase:?}", cxx.display());
        }

        // Every collection is listed; what passes got of it is part of it.
        let events: u64 = r.gc.events.iter().map(|&(_, ns)| ns).sum();
        assert_eq!(events, r.gc.wall_ns, "{}", cxx.display());
        assert_eq!(r.gc.events.len() as u64, r.gc.count, "{}", cxx.display());
        let in_passes: u64 = r.passes.iter().map(|p| p.gc_ns).sum();
        assert!(in_passes <= r.gc.wall_ns, "{}", cxx.display());
    }

    for name in ["a", "b", "c"] {
        let plain = dir.join(format!("{name}-plain.o"));
        let status = Command::new(&cxx)
            .current_dir(dir)
            .args(["-O2", "-c", &format!("{name}.cc"), "-o"])
            .arg(&plain)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            fs::read(dir.join(format!("{name}.o"))).unwrap(),
            fs::read(&plain).unwrap(),
            "{}: {name}.o differs",
            cxx.display()
        );
    }

    // The report follows the build on stderr, and summary.json is written.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("Slowest units"), "{stderr}");
    assert!(stderr.contains("b.cc"), "{stderr}");
    // The records are packed into the session store.
    assert!(dir.join("session/data.json.gz").is_file());
    assert!(!dir.join("session/inv").exists());
    let json = run(gnumonic(&dir.join("cache"))
        .current_dir(dir)
        .args(["report", "--json", "session"]));
    let summary: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(summary["build"]["compiler_runs"], 3);
    let share: u64 = summary["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["attributed_ns"].as_u64().unwrap())
        .sum();
    // Shares are rounded per unit.
    let busy = summary["build"]["compiler_busy_ns"].as_u64().unwrap();
    assert!(share.abs_diff(busy) <= 3, "shares {share} vs busy {busy}");

    let report = run(gnumonic(&dir.join("cache"))
        .current_dir(dir)
        .args(["report", "--top", "2", "session"]));
    assert!(report.status.success());
    let text = String::from_utf8_lossy(&report.stdout);
    assert!(text.contains("Compile time by phase"), "{text}");
    assert!(text.contains("frontend"), "{text}");

    if gnumonic::html::has_page() {
        check_html(dir, &json.stdout);
    } else {
        let required = env::var("GNUMONIC_TEST_REQUIRE").is_ok_and(|v| v == "1");
        assert!(!required, "the HTML report's page is not built");
        eprintln!("skipping the HTML report: its page is not built");
    }

    // CSV export of the packed session.
    let export = run(gnumonic(&dir.join("cache"))
        .current_dir(dir)
        .args(["export", "--out", "csv", "session"]));
    assert!(
        export.status.success(),
        "{}",
        String::from_utf8_lossy(&export.stderr)
    );
    let units = fs::read_to_string(dir.join("csv/units.csv")).unwrap();
    assert_eq!(units.lines().count(), 4, "{units}");
    let functions = fs::read_to_string(dir.join("csv/functions.csv")).unwrap();
    assert!(functions.starts_with("unit,function,name,mangled_name,"));
    assert!(functions.lines().count() > 3);
    let function_passes = fs::read_to_string(dir.join("csv/function_passes.csv")).unwrap();
    assert!(function_passes.starts_with("unit,function,pass,self_ns\n"));
    assert!(function_passes.lines().count() > 3);
    for table in [
        "includes.csv",
        "include_directives.csv",
        "passes.csv",
        "timevars.csv",
        "gc_events.csv",
        "plugin_time.csv",
    ] {
        assert!(dir.join("csv").join(table).is_file(), "{table}");
    }

    // Standalone include cost: <vector> is included by every unit.
    let before = fs::read(dir.join("a.o")).unwrap();
    let headers = run(gnumonic(&dir.join("cache"))
        .current_dir(dir)
        .args(["headers", "--top", "3", "--runs", "1", "session"]));
    let text = String::from_utf8_lossy(&headers.stdout);
    assert!(
        headers.status.success(),
        "{}",
        String::from_utf8_lossy(&headers.stderr)
    );
    assert!(text.contains("vector"), "{text}");
    assert!(dir.join("session/include-cost.json").is_file());
    assert_eq!(
        fs::read(dir.join("a.o")).unwrap(),
        before,
        "headers touched build outputs"
    );

    let session = session_json(&dir.join("session"));
    assert_eq!(session["exit"]["code"], 0);
    assert!(session["end_ns"].as_u64().unwrap() > session["start_ns"].as_u64().unwrap());
    for rec in &recs {
        assert!(rec.time.start_ns >= session["start_ns"].as_u64().unwrap());
        assert!(rec.time.end_ns <= session["end_ns"].as_u64().unwrap());
    }
}

/// `target` relative to `base` (both absolute).
fn pathdiff(target: &Path, base: &Path) -> PathBuf {
    let base = fs::canonicalize(base).unwrap();
    let common = target
        .components()
        .zip(base.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut result = PathBuf::new();
    for _ in base.components().skip(common) {
        result.push("..");
    }
    for c in target.components().skip(common) {
        result.push(c);
    }
    result
}

/// Programs built with AddressSanitizer, run during the build, still work
/// (ASan otherwise aborts because the preload library is loaded first).
fn check_asan_program(cxx: &Path) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("t.cc"),
        "#include <cstdio>\nint main() { int *p = new int[2]; p[1] = 7; std::printf(\"%d\\n\", p[1]); delete[] p; }\n",
    )
    .unwrap();
    let built = Command::new(cxx)
        .current_dir(dir)
        .args(["-fsanitize=address", "t.cc", "-o", "t"])
        .output()
        .unwrap();
    if !built.status.success() {
        eprintln!("skipping ASan check for {}: no libasan", cxx.display());
        return;
    }
    let out = run(gnumonic(&dir.join("cache"))
        .current_dir(dir)
        .env("ASAN_OPTIONS", "detect_leaks=0")
        .args(["--out", "session", "./t"]));
    assert!(
        out.status.success(),
        "{}: ASan program failed under gnumonic:\n{}",
        cxx.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "7\n");
}

/// Objects are the same as without gnumonic with the options that make GCC
/// write its command line into them: the plugin's own options, which name the
/// session, must not get there; those of the user's plugins must.
fn check_recorded_options(cxx: &Path) {
    let cxx = fs::canonicalize(cxx).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("a.cc"),
        "#include <vector>\ntemplate <class T> T f(T t) { return t; }\n\
         int main() { std::vector<int> v(3); return f(0) + (int) v.size() - 3; }\n",
    )
    .unwrap();
    fs::write(dir.join("a.c"), "int main(void) { return 0; }\n").unwrap();
    fs::write(
        dir.join("other.cc"),
        "#include <gcc-plugin.h>\nint plugin_is_GPL_compatible;\n\
         int plugin_init(plugin_name_args *, plugin_gcc_version *) { return 0; }\n",
    )
    .unwrap();
    let headers = Command::new(&cxx)
        .arg("-print-file-name=plugin")
        .output()
        .unwrap();
    let headers = String::from_utf8_lossy(&headers.stdout).trim().to_owned() + "/include";
    let other = run(Command::new(&cxx).current_dir(dir).args([
        "-shared",
        "-fPIC",
        "-fno-rtti",
        "-w",
        &format!("-I{headers}"),
        "other.cc",
        "-o",
        "other.so",
    ]));
    assert!(
        other.status.success(),
        "{}",
        String::from_utf8_lossy(&other.stderr)
    );

    let compile = |flags: &str, source: &str| {
        let lang = if source.ends_with(".c") { "c" } else { "c++" };
        // The same names every time: some of the options record them.
        format!(
            "'{}' -O2 -x {lang} {flags} -c {source} -o out",
            cxx.display()
        )
    };
    let other = "-fplugin=./other.so -fplugin-arg-other-key=value";
    let mut builds = Vec::new();
    for flags in [
        "-g".to_owned(),
        "-frecord-gcc-switches".to_owned(),
        "-flto -frandom-seed=1".to_owned(),
        "-g -flto -ffat-lto-objects -frandom-seed=1".to_owned(),
        format!("-g -frecord-gcc-switches {other}"),
    ] {
        for source in ["a.cc", "a.c"] {
            builds.push((format!("{flags} {source}"), compile(&flags, source)));
        }
    }
    // Compiled and linked: the link runs lto1.
    builds.push((
        "lto link".to_owned(),
        format!(
            "{} && '{}' -O2 -g -flto -frandom-seed=1 out.o -o out",
            compile("-g -flto -frandom-seed=1", "a.cc").replace("-o out", "-o out.o"),
            cxx.display()
        ),
    ));

    for (i, (what, build)) in builds.iter().enumerate() {
        let what = format!("{}: {what}", cxx.display());
        let build = |session: Option<&str>| {
            let mut cmd = match session {
                Some(session) => {
                    let mut cmd = gnumonic(&dir.join("cache"));
                    cmd.args(["--no-report", "--out", session, "--compiler"])
                        .arg(&cxx)
                        .args(["sh", "-c", build]);
                    cmd
                }
                None => {
                    let mut cmd = Command::new("sh");
                    cmd.args(["-c", build]);
                    cmd
                }
            };
            let out = run(cmd.current_dir(dir));
            assert!(
                out.status.success(),
                "{what}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            fs::read(dir.join("out")).unwrap()
        };
        let plain = build(None);
        assert!(
            plain == build(None),
            "{what}: not reproducible to begin with"
        );
        // Two sessions, so two session directories.
        for session in ["session", "another-session"] {
            let session = format!("{session}-{i}");
            assert!(
                plain == build(Some(&session)),
                "{what}: differs when measured"
            );
            assert!(
                !records(&dir.join(&session)).is_empty(),
                "{what}: not measured"
            );
        }
        if what.contains("-fplugin") {
            let find = |text: &[u8]| plain.windows(text.len()).any(|w| w == text);
            assert!(find(b"fplugin-arg-other-key=value"), "{what}");
        }
    }
}

/// Through ccache: a cache miss is measured, a hit is not compiled (so not
/// recorded), and the report says that ccache is in use.
fn check_ccache(cxx: &Path) {
    let Some(ccache) = resolve(Path::new("ccache")) else {
        eprintln!("skipping ccache check: ccache not installed");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("a.cc"),
        "#include <map>\nint a() { std::map<int, int> m; return m.size(); }\n",
    )
    .unwrap();
    // -g makes GCC write its command line into the object. What ccache has
    // without gnumonic, in a cache of its own:
    let plain = run(Command::new(&ccache)
        .current_dir(dir)
        .env("CCACHE_DIR", dir.join("ccache-plain"))
        .arg(cxx)
        .args(["-O2", "-g", "-c", "a.cc", "-o", "a.o"]));
    assert!(plain.status.success());
    let plain = fs::read(dir.join("a.o")).unwrap();

    let build = |session: &str| {
        run(gnumonic(&dir.join("cache"))
            .current_dir(dir)
            .env("CCACHE_DIR", dir.join("ccache"))
            .args(["--out", session, "--compiler"])
            .arg(cxx)
            .arg(&ccache)
            .arg(cxx)
            .args(["-O2", "-g", "-c", "a.cc", "-o", "a.o"]))
    };
    let miss = build("miss");
    assert!(
        miss.status.success(),
        "{}",
        String::from_utf8_lossy(&miss.stderr)
    );
    assert_eq!(
        records(&dir.join("miss")).len(),
        1,
        "ccache miss not measured"
    );
    assert!(String::from_utf8_lossy(&miss.stderr).contains("ccache is in use"));
    let measured = fs::read(dir.join("a.o")).unwrap();
    assert!(measured == plain, "ccache caches another object");

    let hit = build("hit");
    assert!(hit.status.success());
    assert_eq!(records(&dir.join("hit")).len(), 0, "ccache hit recorded");
    assert!(String::from_utf8_lossy(&hit.stderr).contains("ccache may have served"));
    assert!(fs::read(dir.join("a.o")).unwrap() == measured);

    // A unit cached without gnumonic is a hit with it: the keys are the same.
    let mut cached = gnumonic(&dir.join("cache"));
    cached
        .current_dir(dir)
        .env("CCACHE_DIR", dir.join("ccache-plain"))
        .args(["--out", "plain-hit", "--compiler"])
        .arg(cxx)
        .arg(&ccache)
        .arg(cxx)
        .args(["-O2", "-g", "-c", "a.cc", "-o", "a.o"]);
    assert!(run(&mut cached).status.success());
    assert_eq!(records(&dir.join("plain-hit")).len(), 0, "another key");
}

/// Everything is written to .gnumonic in the directory it is run in, whatever
/// the path of that is, and nothing remains elsewhere.
fn check_one_place(cxx: &Path) {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["plain", "a  b", "a:b $c"] {
        let dir = tmp.path().join(name);
        let home = tmp.path().join("home");
        let runtime = tmp.path().join("runtime");
        for d in [&dir, &home, &runtime] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(dir.join("a.cc"), "int f(int x) { return x + 1; }\n").unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_gnumonic"));
        cmd.env_remove("GNUMONIC_CACHE_DIR")
            .env_remove("XDG_CACHE_HOME")
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &runtime)
            .current_dir(&dir)
            .args(["--compiler"])
            .arg(cxx)
            .arg(cxx)
            .args(["-c", "a.cc", "-o", "a.o"]);
        let out = run(&mut cmd);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}: {stderr}");
        assert!(!stderr.contains("ld.so"), "{name}: {stderr}");

        let root = dir.join(".gnumonic");
        let session = gnumonic::summary::latest_session(&dir).unwrap();
        assert_eq!(session.parent(), Some(root.as_path()), "{name}");
        assert_eq!(records(&session).len(), 1, "{name}: {stderr}");
        assert_eq!(fs::read_to_string(root.join(".gitignore")).unwrap(), "*\n");
        for kind in ["plugins", "preload"] {
            let count = fs::read_dir(root.join("cache").join(kind)).unwrap().count();
            assert!(count > 0, "{name}: {kind}");
        }
        for d in [&home, &runtime] {
            let left: Vec<_> = fs::read_dir(d)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            assert!(left.is_empty(), "{name}: {left:?}");
        }
    }
}

#[test]
fn captures_compiler_runs() {
    let require = env::var("GNUMONIC_TEST_REQUIRE").is_ok_and(|v| v == "1");
    let mut tested = 0;
    for cxx in compilers() {
        let Some(cxx) = resolve(&cxx).filter(|c| has_plugin_headers(c)) else {
            assert!(!require, "{}: not usable", cxx.display());
            eprintln!("skipping {}", cxx.display());
            continue;
        };
        check_capture(&cxx);
        check_recorded_options(&cxx);
        check_asan_program(&cxx);
        check_ccache(&cxx);
        check_one_place(&cxx);
        tested += 1;
    }
    assert!(tested > 0 || !require, "no compiler tested");
}
