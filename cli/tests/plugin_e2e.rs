// SPDX-License-Identifier: Apache-2.0
//
// End-to-end tests of the plugin against real GCC installations.
//
// Compilers: GNUMONIC_TEST_COMPILERS, a ':'-separated list of C++ drivers
// (default: g++). A compiler without plugin headers is skipped, unless
// GNUMONIC_TEST_REQUIRE=1 (used in CI), in which case the test fails.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gnumonic::invocation::{BodyKind, Invocation, Phase, RequestItem, RequestKind, Timevar};

const SAMPLE_CXX: &str = r#"
#include <algorithm>
#include <map>
#include <string>
#include <vector>

template <int N> struct Fib { static constexpr long v = Fib<N - 1>::v + Fib<N - 2>::v; };
template <> struct Fib<0> { static constexpr long v = 0; };
template <> struct Fib<1> { static constexpr long v = 1; };

template <int N> long work(std::vector<long> &v)
{
  std::sort(v.begin(), v.end());
  return static_cast<long>(v.size()) + Fib<N>::v + work<N - 1>(v);
}
template <> long work<0>(std::vector<long> &) { return 0; }

int main()
{
  std::map<std::string, std::vector<long>> m;
  m["a"].push_back(1);
  return static_cast<int>(work<30>(m["a"]));
}
"#;

const SAMPLE_C: &str = r#"
static int square(int x) { return x * x; }
int sum(const int *a, int n) { int s = 0; for (int i = 0; i < n; ++i) s += square(a[i]); return s; }
"#;

const BROKEN_CXX: &str = "int main() { return undefined_name; }\n";

// Every function template and member of a class template here is named
// t_<times its body is instantiated>_...; heavy's body has most of the time.
const BODIES_CXX: &str = r#"
template <int N> constexpr int t_1_burn() { int s = 0; for (int i = 0; i < N; ++i) s += i % 7; return s; }
template <class T> auto t_1_inner(T t) { return t + 1; }
template <class T> auto t_1_outer(T t) { auto x = t_1_inner(t); static_assert(sizeof x == sizeof(int), ""); return x; }
template <class T> int t_1_local(T t) { struct L { T v; int t_1_get() const { return v; } }; return L{t}.t_1_get(); }
template <class T> struct C { T v; C(T t) : v(t) {} int t_1_used() const { return v; } int t_0_unused() const { return v.nope; } };
template <int N> int t_1_heavy() { constexpr int v = t_1_burn<N>(); return v; }
template <class T> int t_2_twice(T t) { return t * 2; }
template <int N> int t_6_rec() { if constexpr (N > 0) return t_6_rec<N - 1>() + 1; else return 0; }
int plain(int x) { return x; }
struct Plain { int in_class() const { return 4; } };
int main()
{
  return t_1_outer(1) + t_1_local(1) + C<int>{1}.t_1_used() + t_1_heavy<200000>() + t_2_twice(1) + t_2_twice(1L)
    + t_6_rec<5>() + plain(1) + Plain().in_class();
}
"#;

// Requests on lines 5 and 6, all put off to the end of the unit.
const REQUESTS_CXX: &str = r#"
template <class T> struct Held { T v; Held(T t) : v(t) {} int get() const { return int(v); } };
template <class T> int last(T t) { return Held<T>(t).get(); }
template <class T> int middle(T t) { return last(t); }
int first() { return middle(1); }
int second() { return last(2L); }
"#;

// Errors in the middle of bodies.
const BROKEN_BODIES_CXX: &str = r#"
template <class T> int bad(T t) { return t.nope + [&] { return t.also_nope; }(); }
template <class T> auto bad2(T t) { struct L { int f() { return undeclared; } }; return L{}.f(); }
int ok() { return 1; }
int broken() { return undeclared + [] { return also_undeclared; }(); }
int main() { return bad(1) + bad2(2) + ok(); }
int after() { return ok(); }
"#;

/// Functions that are hard to tell apart, in a header two units include.
const IDENT_H: &str = r#"
#include <string>
#include <utility>
struct S {
  std::string a;
  S() = default;
  int f(int) const & { return 1; } int f(int) && { return 2; } int f(long) { return 3; }
  operator int() const { return 4; } operator long() const { return 5; }
  virtual ~S() {}
};
template <class T> int g(T t) { auto l1 = [](T x) { return x; }; auto l2 = [](T x) { return x + 1; }; return l1(t) + l2(t); }
template <class T> int h(T) { return 1; }
template <class T> int h(T *) { return 2; }
inline int local() { struct L { int v() { return 1; } }; return L().v(); }
inline int other_local() { struct L { int v() { return 2; } }; return L().v(); }
inline int over(int) { return 1; } inline int over(double) { return 2; }
namespace { inline int hidden() { return 7; } }
template <class... A> int many(A... a) { return sizeof...(a); }
inline bool operator==(const S &, const S &) { return true; }
inline int unused(int x) { return g(x) + h(&x); }
// The same type, written with its default or not.
enum class Kind { plain, sized };
template <class T, Kind K = Kind::sized> struct Range {};
template <class R> int sized(R) { return 1; }
// Two templates that make the same signature.
template <class T> struct Same { using type = T; };
template <class T> bool eq(Range<T>, typename Same<Range<T>>::type) { return true; }
template <class T> bool eq(typename Same<Range<T>>::type, Range<T>) { return false; }
struct ToRange { operator Range<int>() const { return {}; } };
// Declared before it is defined, in one unit.
#ifdef FORWARD
template <class T> int later(T);
inline int early() { return later(1); }
#endif
template <class T> int later(T) { return 3; }
"#;

const IDENT_A: &str = r#"
#define FORWARD
#include "ident.h"
int a() {
  S s; S t = s; S u = std::move(t); int x = 0;
  return static_cast<const S &>(s).f(1) + std::move(s).f(1) + s.f(1L) + g(1) + h(&x) + h(1) + local() + other_local() + over(1)
    + hidden() + many(1, 2.0) + (s == u) + int(s) + long(s) + sized(Range<int>()) + eq(ToRange(), Range<int>()) + early();
}
"#;

const IDENT_B: &str = r#"
#include "ident.h"
int b() {
  S s;
  return g(2L) + over(1.0) + many() + hidden() + local() + sized(Range<int, Kind::sized>()) + eq(Range<int>(), ToRange()) + later(2);
}
"#;

fn compilers() -> Vec<PathBuf> {
    env::var("GNUMONIC_TEST_COMPILERS")
        .unwrap_or_else(|_| "g++".to_owned())
        .split(':')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn require() -> bool {
    env::var("GNUMONIC_TEST_REQUIRE").is_ok_and(|v| v == "1")
}

/// The program under test: the one cargo built, or a release's.
fn binary() -> PathBuf {
    env::var_os("GNUMONIC_TEST_BINARY")
        .map_or_else(|| env!("CARGO_BIN_EXE_gnumonic").into(), PathBuf::from)
}

fn query(cxx: &Path, flag: &str) -> String {
    let out = Command::new(cxx).arg(flag).output().expect("run compiler");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn has_plugin_headers(cxx: &Path) -> bool {
    Path::new(&query(cxx, "-print-file-name=plugin"))
        .join("include/gcc-plugin.h")
        .is_file()
}

fn run(cmd: &mut Command) -> Output {
    cmd.output()
        .unwrap_or_else(|e| panic!("cannot run {cmd:?}: {e}"))
}

struct Fixture {
    cxx: PathBuf,
    version: String,
    dir: tempfile::TempDir,
    plugin: PathBuf,
}

impl Fixture {
    fn new(cxx: &Path) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let setup = run(Command::new(binary())
            .args(["setup", "--compiler"])
            .arg(cxx)
            .env("GNUMONIC_CACHE_DIR", dir.path().join("cache")));
        let stdout = String::from_utf8_lossy(&setup.stdout);
        assert!(
            setup.status.success(),
            "setup failed for {}:\n{stdout}{}",
            cxx.display(),
            String::from_utf8_lossy(&setup.stderr)
        );
        // "ready  GCC <version> (<target>): <plugin path>"
        let plugin = stdout
            .lines()
            .find_map(|l| l.strip_prefix("ready  ")?.split_once("): ").map(|(_, p)| p))
            .map(PathBuf::from)
            .expect("plugin path in setup output");
        assert!(plugin.is_file());

        fs::write(dir.path().join("sample.cc"), SAMPLE_CXX).unwrap();
        fs::write(dir.path().join("sample.c"), SAMPLE_C).unwrap();
        fs::write(dir.path().join("broken.cc"), BROKEN_CXX).unwrap();
        fs::write(dir.path().join("bodies.cc"), BODIES_CXX).unwrap();
        fs::write(dir.path().join("requests.cc"), REQUESTS_CXX).unwrap();
        fs::write(dir.path().join("broken-bodies.cc"), BROKEN_BODIES_CXX).unwrap();
        fs::write(dir.path().join("ident.h"), IDENT_H).unwrap();
        fs::write(dir.path().join("ident-a.cc"), IDENT_A).unwrap();
        fs::write(dir.path().join("ident-b.cc"), IDENT_B).unwrap();
        Fixture {
            cxx: cxx.to_path_buf(),
            version: query(cxx, "-dumpfullversion"),
            dir,
            plugin,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn compile(
        &self,
        source: &str,
        output: &str,
        plugin_args: Option<&[&str]>,
        extra: &[&str],
    ) -> Output {
        let mut cmd = Command::new(&self.cxx);
        cmd.current_dir(self.dir.path())
            .args(extra)
            .args(["-O2", "-c", source, "-o", output]);
        if let Some(args) = plugin_args {
            cmd.arg(format!("-fplugin={}", self.plugin.display()))
                .arg(format!(
                    "-fplugin-arg-gnumonic-out={}",
                    self.path("out").display()
                ));
            for arg in args {
                cmd.arg(format!("-fplugin-arg-gnumonic-{arg}"));
            }
        }
        run(&mut cmd)
    }

    /// Records written since the last call, which are then removed.
    fn take_records(&self) -> Vec<Invocation> {
        let inv = self.path("out/inv");
        let mut records = Vec::new();
        for entry in fs::read_dir(&inv).into_iter().flatten() {
            let path = entry.unwrap().path();
            assert_eq!(
                path.extension().and_then(|e| e.to_str()),
                Some("json"),
                "{}",
                path.display()
            );
            records.push(Invocation::read(&path).unwrap());
            fs::remove_file(&path).unwrap();
        }
        records
    }

    fn major(&self) -> u32 {
        self.version.split('.').next().unwrap().parse().unwrap()
    }
}

fn assert_same_output(with: &Output, without: &Output, what: &str) {
    assert_eq!(
        with.status.code(),
        without.status.code(),
        "{what}: exit status differs"
    );
    assert_eq!(
        String::from_utf8_lossy(&with.stderr),
        String::from_utf8_lossy(&without.stderr),
        "{what}: stderr differs"
    );
    assert_eq!(with.stdout, without.stdout, "{what}: stdout differs");
}

fn check_compiler(cxx: &Path) {
    let f = Fixture::new(cxx);
    let tag = format!("GCC {}", f.version);

    // Transparency: identical objects and output with and without the plugin.
    // The driver is g++, which treats .c as C++ unless told otherwise.
    for (src, obj, lang) in [("sample.cc", "x.o", "c++"), ("sample.c", "c.o", "c")] {
        let lang = ["-x", lang];
        let without = f.compile(src, &format!("plain-{obj}"), None, &lang);
        let with = f.compile(src, &format!("plugin-{obj}"), Some(&[]), &lang);
        assert!(without.status.success(), "{tag}: {src} does not compile");
        assert_same_output(&with, &without, &format!("{tag} {src}"));
        assert_eq!(
            fs::read(f.path(&format!("plugin-{obj}"))).unwrap(),
            fs::read(f.path(&format!("plain-{obj}"))).unwrap(),
            "{tag} {src}: object files differ"
        );
    }

    let records = f.take_records();
    assert_eq!(records.len(), 2, "{tag}: one record per compiler process");
    let cxx_rec = records
        .iter()
        .find(|r| r.unit.main_input.as_deref() == Some("sample.cc"))
        .expect("record for sample.cc");
    let c_rec = records
        .iter()
        .find(|r| r.unit.main_input.as_deref() == Some("sample.c"))
        .expect("record for sample.c");

    assert_eq!(cxx_rec.gcc.version, f.version);
    assert_eq!(cxx_rec.gcc.frontend.as_deref(), Some("cc1plus"));
    assert_eq!(c_rec.gcc.frontend.as_deref(), Some("cc1"));
    assert!(cxx_rec.time.end_ns > cxx_rec.time.start_ns);
    assert!(cxx_rec.memory.peak_rss_bytes > 1 << 20);
    assert!(!cxx_rec.status.errors);
    assert_eq!(
        cxx_rec.diagnostics.stale_pass_frames, 0,
        "{tag}: stale pass frames"
    );

    let expand = cxx_rec
        .passes
        .iter()
        .find(|p| p.name == "expand")
        .unwrap_or_else(|| panic!("{tag}: no 'expand' pass"));
    assert_eq!(expand.kind, "rtl");
    assert!(expand.count > 0 && expand.self_ns > 0);
    for p in &cxx_rec.passes {
        assert!(
            p.self_ns <= p.inclusive_ns,
            "{tag}: pass {} self > inclusive",
            p.name
        );
    }
    let pass_self: u64 = cxx_rec.passes.iter().map(|p| p.self_ns).sum();
    assert!(
        pass_self < cxx_rec.time.wall_ns(),
        "{tag}: pass time exceeds wall time"
    );
    assert!(
        cxx_rec
            .functions
            .iter()
            .any(|f| f.name == "main" && f.passes_ns > 0),
        "{tag}: main not among top functions"
    );

    // Timevars: on by default from GCC 15 only (too expensive before).
    let default_tv = cxx_rec.timevars().unwrap();
    if f.major() >= 15 {
        assert!(
            !default_tv.is_empty(),
            "{tag}: timevars expected by default"
        );
    } else {
        assert!(
            default_tv.is_empty(),
            "{tag}: timevars should be off by default"
        );
    }
    let with = f.compile("sample.cc", "tv.o", Some(&["timevars=1"]), &[]);
    assert!(
        with.status.success() && with.stderr.is_empty(),
        "{tag}: timevars=1 must not print"
    );
    let records = f.take_records();
    let tv = records[0].timevars().unwrap();
    assert!(
        tv.iter()
            .any(|t| t.name == "phase parsing" && t.wall_ns > 0),
        "{tag}: phase parsing timevar missing: {tv:?}"
    );
    check_phases(&tag, &records[0], &tv);

    // A user-requested -ftime-report still reaches stderr.
    let report = f.compile("sample.cc", "tr.o", Some(&[]), &["-ftime-report"]);
    assert!(report.status.success());
    assert!(
        String::from_utf8_lossy(&report.stderr).contains("TOTAL"),
        "{tag}: -ftime-report output lost"
    );
    assert_eq!(f.take_records().len(), 1);

    // Compilation errors: same diagnostics and exit status.
    let without = f.compile("broken.cc", "b1.o", None, &[]);
    let with = f.compile("broken.cc", "b2.o", Some(&[]), &[]);
    assert!(!without.status.success());
    assert_same_output(&with, &without, &format!("{tag} broken.cc"));
    let records = f.take_records();
    assert_eq!(records.len(), 1);
    assert!(records[0].status.errors);

    // A record that cannot be written is told, and changes nothing else.
    let without = f.compile("sample.cc", "r1.o", None, &[]);
    let nowhere = format!("out={}", f.path("sample.c").display());
    let with = f.compile("sample.cc", "r2.o", Some(&[&nowhere]), &[]);
    assert_eq!(with.status.code(), without.status.code());
    let stderr = String::from_utf8_lossy(&with.stderr);
    assert_eq!(stderr.lines().count(), 1, "{tag}: {stderr}");
    assert!(
        stderr.starts_with("gnumonic: cannot write ") && stderr.ends_with(": Not a directory\n"),
        "{tag}: {stderr}"
    );
    assert_eq!(
        fs::read(f.path("r2.o")).unwrap(),
        fs::read(f.path("r1.o")).unwrap()
    );

    check_requests(&f, &tag);
    check_identities(&f, &tag);
    check_bodies(&f, &tag);
    check_includes(&f, &tag);
}

/// Finding the file of every directive changes nothing the compiler prints or
/// writes, and finds the file it reads.
fn check_includes(f: &Fixture, tag: &str) {
    for d in ["inc/a", "inc/b", "sys", "w1", "w2"] {
        fs::create_dir_all(f.path(d)).unwrap();
    }
    for (name, text) in [
        // x.h is another file from each of the two directories.
        ("inc/a/x.h", "#pragma once\nstruct AX { int i; };\n"),
        (
            "inc/b/x.h",
            "#ifndef BX\n#define BX\nstruct BX_ { int i; };\n#endif\n",
        ),
        (
            "inc/a/top.h",
            "#include \"x.h\"\n#include \"x.h\"\n#include <both.h>\n",
        ),
        (
            "inc/b/top.h",
            "#include \"x.h\"\n#include \"../a/x.h\"\n#include <both.h>\n",
        ),
        (
            "sys/both.h",
            "#ifndef BOTH\n#define BOTH\n#include <stddef.h>\n#endif\n",
        ),
        // Wrappers: each goes on to the next one, found after it.
        (
            "w1/wrap.h",
            "#ifndef W1\n#define W1\n#include_next <wrap.h>\n#endif\n",
        ),
        (
            "w2/wrap.h",
            "#ifndef W2\n#define W2\n#include_next <wrap.h>\n#include_next \"wrap.h\"\n#endif\n",
        ),
        ("sys/wrap.h", "#pragma once\n"),
        (
            "wraps.c",
            "#include <wrap.h>\n#include \"w2/wrap.h\"\nint f(void) { return 0; }\n",
        ),
        ("inc/once.h", "struct Once { int i; };\n"),
        (
            "inc/pre.h",
            "#ifndef PRE\n#define PRE\n#define NAME \"inc/once.h\"\n#endif\n",
        ),
        (
            "includes.c",
            "#include \"inc/pre.h\"\n#import NAME\n#import \"inc/once.h\"\n\
             #include \"inc/a/top.h\"\n#include \"inc/b/top.h\"\n\
             #if __has_include(<no-such.h>)\n#include <no-such.h>\n#endif\n\
             #if __has_include(\"inc/b/x.h\")\n#include \"inc/b/x.h\"\n#endif\n\
             #include <limits.h>\n#include <limits.h>\n\
             int f(void) { struct Once o = {1}; return o.i; }\n",
        ),
        (
            "missing.c",
            "#include \"inc/a/x.h\"\n#include \"inc/no-such.h\"\n#include <no-such.h>\n\
             int f(void) { return undefined; }\n",
        ),
        ("missing-nested.c", "#include \"inc/nested.h\"\n"),
        ("inc/nested.h", "#include \"x.h\"\n"),
    ] {
        fs::write(f.path(name), text).unwrap();
    }
    for lang in ["c", "c++"] {
        for (source, flags) in [
            ("includes.c", "-MD -MP -MF deps"),
            ("includes.c", "-MMD -MF deps -H"),
            (
                "includes.c",
                "-include inc/pre.h -include inc/a/x.h -Wall -Wextra",
            ),
            ("includes.c", "-iquote inc/b -Wp,-I,inc/a"),
            ("wraps.c", "-isystem w1 -isystem w2 -isystem sys"),
            ("wraps.c", "-I w1 -I w2/ -I sys"),
            ("wraps.c", "-iquote w2 -I w1 -I w2 -I sys"),
            ("missing.c", "-MD -MF deps"),
            ("missing.c", "-fmax-errors=1"),
            ("missing-nested.c", "-I inc/a -I sys"),
            ("missing-nested.c", ""),
            // Only dependencies; gnumonic does not measure these, but still.
            ("includes.c", "-M"),
            ("missing.c", "-M"),
            ("missing.c", "-MM -MG"),
        ] {
            let what = format!("{tag} {lang} {source} {flags}");
            let args: Vec<&str> = ["-x", lang, "-isystem", "sys"]
                .into_iter()
                .chain(flags.split_whitespace())
                .collect();
            let run = |plugin: Option<&[&str]>| {
                let _ = fs::remove_file(f.path("deps"));
                let _ = fs::remove_file(f.path("inc.o"));
                let out = f.compile(source, "inc.o", plugin, &args);
                (
                    out,
                    fs::read(f.path("deps")).ok(),
                    fs::read(f.path("inc.o")).ok(),
                )
            };
            let without = run(None);
            let with = run(Some(&[]));
            assert_same_output(&with.0, &without.0, &what);
            assert_eq!(with.1, without.1, "{what}: dependencies differ");
            assert!(with.2 == without.2, "{what}: output differs");
            for r in f.take_records() {
                check_directives(&r, &what);
            }
        }
    }

    // What was skipped is known.
    let out = f.compile(
        "includes.c",
        "inc.o",
        Some(&[]),
        &["-x", "c", "-isystem", "sys"],
    );
    assert!(out.status.success());
    let r = &f.take_records()[0];
    let skipped: Vec<(String, String)> = gnumonic::include_graph::edges(r)
        .into_iter()
        .filter(|e| !e.read)
        .map(|e| {
            let to =
                e.to.unwrap_or_else(|| panic!("{tag}: {} not known", e.name));
            let name = |p: &Path| {
                p.strip_prefix(f.dir.path())
                    .unwrap_or(p)
                    .display()
                    .to_string()
            };
            (name(&e.from), name(&to))
        })
        .filter(|(from, _)| !from.starts_with('/'))
        .collect();
    for (from, to) in [
        ("includes.c", "inc/once.h"),
        ("inc/a/top.h", "inc/a/x.h"),
        ("inc/b/top.h", "inc/a/x.h"),
        ("inc/b/top.h", "sys/both.h"),
    ] {
        assert!(
            skipped.contains(&(from.to_owned(), to.to_owned())),
            "{tag}: {from} -> {to}: {skipped:?}"
        );
    }
}

/// Every directive has the file libcpp found, which is the one it read.
fn check_directives(r: &Invocation, what: &str) {
    let Some(inc) = &r.includes else { return };
    assert_eq!(inc.directives.len(), inc.directive_files.len(), "{what}");
    let path = |file: usize| {
        let cwd = Path::new(&r.process.cwd);
        fs::canonicalize(cwd.join(&inc.files[file].path)).ok()
    };
    for (d, &file) in inc.directives.iter().zip(&inc.directive_files) {
        if d.5 >= 0 {
            let read = inc.nodes[d.5 as usize].0;
            // Not known where the compilation ended early.
            if file >= 0 || !r.status.errors {
                assert!(file >= 0, "{what}: {d:?}");
                assert_eq!(path(file as usize), path(read), "{what}: {d:?}");
            }
        }
    }
}

/// The front end's time in function bodies: every body once, what it is, and
/// self times that add up to no more than the front end's time.
fn check_bodies(f: &Fixture, tag: &str) {
    let flags = ["-std=c++17"];
    let without = f.compile("bodies.cc", "b.o", None, &flags);
    let with = f.compile("bodies.cc", "b-plugin.o", Some(&[]), &flags);
    assert!(without.status.success(), "{tag}: bodies.cc");
    assert_same_output(&with, &without, &format!("{tag} bodies.cc"));
    assert_eq!(
        fs::read(f.path("b.o")).unwrap(),
        fs::read(f.path("b-plugin.o")).unwrap(),
        "{tag} bodies.cc: object files differ"
    );
    let records = f.take_records();
    let r = &records[0];
    let d = &r.diagnostics;
    assert_eq!(
        (d.bodies_unmatched, d.bodies_dropped, d.bodies_open),
        (0, 0, 0),
        "{tag}"
    );

    let bodies: Vec<_> = r
        .functions
        .iter()
        .filter_map(|f| Some((f.name.to_owned(), f.body?)))
        .collect();
    let of = |kind: BodyKind, part: &str| {
        bodies
            .iter()
            .filter(|(n, b)| b.kind == kind && !b.clone && n.contains(part))
            .count()
    };
    for (name, count) in [
        ("t_1_burn", 1),
        ("t_1_inner", 1),
        ("t_1_outer", 1),
        ("t_1_local", 1),
        ("t_1_used", 1),
        ("t_0_unused", 0),
        ("t_1_heavy", 1),
        ("t_2_twice", 2),
        ("t_6_rec", 6),
    ] {
        let named = |kind| {
            // "t_1_local" also names its local class's members.
            bodies
                .iter()
                .filter(|(n, b)| {
                    b.kind == kind && !b.clone && n.contains(name) && !n.contains("t_1_get")
                })
                .count()
        };
        assert_eq!(
            named(BodyKind::Instance),
            count,
            "{tag}: {name}: {bodies:?}"
        );
        assert_eq!(named(BodyKind::Template), 1, "{tag}: {name}: {bodies:?}");
    }
    assert_eq!(of(BodyKind::Instance, "t_1_get"), 1, "{tag}: {bodies:?}");
    assert_eq!(of(BodyKind::Source, "plain"), 1, "{tag}: {bodies:?}");
    assert_eq!(of(BodyKind::Other, "in_class"), 1, "{tag}: {bodies:?}");
    // The constructor's variants are made from it.
    assert!(
        bodies.iter().any(|(n, b)| b.clone && n.contains("C<")),
        "{tag}: {bodies:?}"
    );

    let own: u64 = bodies.iter().map(|(_, b)| b.self_ns).sum();
    let frontend = r
        .phases()
        .iter()
        .find(|(p, _)| *p == Phase::Frontend)
        .unwrap()
        .1;
    assert!(
        own <= frontend,
        "{tag}: bodies {own} > front end {frontend}"
    );
    assert!(bodies.iter().all(|(_, b)| b.self_ns <= b.inclusive_ns));
    // Evaluating the constant is part of the body that needs it.
    let heaviest = bodies.iter().max_by_key(|(_, b)| b.self_ns).unwrap();
    assert!(heaviest.0.contains("t_1_heavy"), "{tag}: {heaviest:?}");

    let without = f.compile("broken-bodies.cc", "x.o", None, &flags);
    let with = f.compile("broken-bodies.cc", "x.o", Some(&[]), &flags);
    assert!(!without.status.success());
    assert_same_output(&with, &without, &format!("{tag} broken-bodies.cc"));
    let records = f.take_records();
    let after = records[0]
        .functions
        .iter()
        .any(|f| f.name.contains("after") && f.body.is_some_and(|b| b.kind == BodyKind::Source));
    assert!(after, "{tag}: no body after the errors");

    // C: every body is one in the source.
    let with = f.compile("sample.c", "c.o", Some(&[]), &["-x", "c"]);
    assert!(with.status.success());
    let records = f.take_records();
    let mut names: Vec<_> = records[0]
        .functions
        .iter()
        .filter(|f| f.body.is_some_and(|b| b.kind == BodyKind::Source))
        .map(|f| f.name.to_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["square", "sum"], "{tag}");
    let d = &records[0].diagnostics;
    assert_eq!((d.bodies_unmatched, d.bodies_open), (0, 0), "{tag}");

    // Link-time optimization loads the plugin into lto1, which has no bodies.
    let with = f.compile("bodies.cc", "lto.o", Some(&[]), &["-std=c++17", "-flto"]);
    assert!(with.status.success(), "{tag}: -flto");
    f.take_records();
    let mut link = Command::new(&f.cxx);
    link.current_dir(f.dir.path())
        .args(["-O2", "-flto", "lto.o", "-o", "lto"])
        .arg(format!("-fplugin={}", f.plugin.display()))
        .arg(format!(
            "-fplugin-arg-gnumonic-out={}",
            f.path("out").display()
        ));
    let out = run(&mut link);
    assert!(
        out.status.success(),
        "{tag}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for r in f.take_records() {
        assert_eq!(r.gcc.frontend.as_deref(), Some("lto1"), "{tag}");
        assert!(r.functions.iter().all(|f| f.body.is_none()), "{tag}");
        assert_eq!(r.diagnostics.bodies_open, 0, "{tag}");
    }
}

/// The coarse phases cover the whole process and agree with GCC's own phase
/// timevars, which use nearly the same boundaries.
/// Through which templates, and from where, functions came to be processed.
fn check_requests(f: &Fixture, tag: &str) {
    let mut identities = Vec::new();
    for sampling in ["sampling=0", "sampling=1"] {
        let without = f.compile("requests.cc", "plain-r.o", None, &[]);
        let with = f.compile("requests.cc", "plugin-r.o", Some(&[sampling]), &[]);
        assert_same_output(&with, &without, &format!("{tag} requests"));
        assert_eq!(
            fs::read(f.path("plugin-r.o")).unwrap(),
            fs::read(f.path("plain-r.o")).unwrap(),
            "{tag} requests: object files differ"
        );
        let r = &f.take_records()[0];
        let req = r.requests.as_ref().expect("requests");
        let way = |name: &str| -> Vec<String> {
            let i = r.functions.list.iter().position(|f| f.name == name);
            let mut at = i.map_or(-1, |i| r.functions.requests[i]);
            let mut way = Vec::new();
            while let Ok(n) = usize::try_from(at) {
                let item = &req.items[req.nodes[n].1];
                way.push(match (item.kind, usize::try_from(item.function)) {
                    (RequestKind::Place, _) => {
                        format!("{}:{}", req.files[item.file as usize], item.line)
                    }
                    (_, Ok(row)) => r.functions.list[row].name.to_string(),
                    _ => item.name.to_string(),
                });
                at = req.nodes[n].0;
            }
            way
        };
        assert_eq!(
            way("last<int>"),
            ["last<int>", "middle<int>", "requests.cc:5"],
            "{tag}"
        );
        assert_eq!(way("last<long int>"), ["last<long int>", "requests.cc:6"]);
        let get = way("Held<int>::get");
        assert_eq!(get[1..], ["last<int>", "middle<int>", "requests.cc:5"]);
        assert!(way("first").is_empty(), "{tag}: no template is involved");
        let place = |item: &RequestItem| item.kind == RequestKind::Place;
        assert!(
            req.items
                .iter()
                .all(|i| !place(i) || i.arguments.is_empty())
        );
        // All classes, whether or not a sample was taken in them.
        let held: Vec<u64> = req
            .classes
            .iter()
            .filter(|&&(of, _)| req.class_templates[of].0.starts_with("Held<"))
            .map(|&(_, identity)| identity)
            .collect();
        assert!(held.len() == 2 && held[0] != held[1], "{tag}: {held:?}");
        if sampling == "sampling=0" {
            identities = held;
        } else {
            let sorted = |mut v: Vec<u64>| {
                v.sort_unstable();
                v
            };
            // The same in other compiles.
            assert_eq!(sorted(held), sorted(identities.clone()), "{tag}");
        }
        if sampling == "sampling=0" {
            assert_eq!(req.samples, 0, "{tag}");
        }
    }

    // Most of the front end's time is in one template's instance.
    f.compile("bodies.cc", "plugin-b.o", Some(&["sampling=1"]), &[]);
    let r = &f.take_records()[0];
    let req = r.requests.as_ref().expect("requests");
    let phase = r
        .phases()
        .iter()
        .find(|p| p.0 == Phase::Frontend)
        .unwrap()
        .1;
    let sampled = req.lexing_ns + req.lost_ns + req.nodes.iter().map(|n| n.2).sum::<u64>();
    assert!(req.samples > 10, "{tag}: {} samples", req.samples);
    // Not more than measured, but for the CPU clock, which can run a little
    // faster than the wall clock (in virtual machines, by several percent
    // when they are busy). Counting samples twice would be far more.
    assert!(sampled <= phase + phase / 4, "{tag}: {sampled} of {phase}");
    let heavy: u64 = req
        .nodes
        .iter()
        .filter(|n| {
            let function = usize::try_from(req.items[n.1].function).ok();
            function.is_some_and(|i| r.functions.list[i].name.starts_with("t_1_heavy"))
        })
        .map(|n| n.2)
        .sum();
    assert!(heavy * 2 > sampled, "{tag}: {heavy} of {sampled}");
}

/// What tells functions apart is what their mangled names do, in every unit:
/// one for each, also of those no unit emits. Internal ones are others in
/// each unit.
fn check_identities(f: &Fixture, tag: &str) {
    let mut of_identity: HashMap<u64, String> = HashMap::new();
    let mut of_mangled: HashMap<String, u64> = HashMap::new();
    let mut told = 0;
    for unit in ["ident-a", "ident-b"] {
        let source = format!("{unit}.cc");
        let without = f.compile(&source, "plain-i.o", None, &[]);
        let with = f.compile(&source, "plugin-i.o", Some(&["verify-identities=1"]), &[]);
        assert_same_output(&with, &without, &format!("{tag} {unit}"));
        assert_eq!(
            fs::read(f.path("plugin-i.o")).unwrap(),
            fs::read(f.path("plain-i.o")).unwrap(),
            "{tag} {unit}: object files differ"
        );
        let r = &f.take_records()[0];
        let mangled = r.functions.mangled.as_ref().expect("mangled names");
        let mut in_unit: HashMap<u64, String> = HashMap::new();
        for (i, row) in r.functions.list.iter().enumerate() {
            let (Some(identity), Some(name)) = (r.functions.identities[i], &mangled[i]) else {
                continue;
            };
            told += 1;
            let again = in_unit.insert(identity, name.clone());
            assert!(
                again.as_ref().is_none_or(|n| n == name),
                "{tag} {unit}: {identity:x} is {name} and {again:?}"
            );
            if row.flags & 2 == 0 {
                continue;
            }
            let other = of_identity.insert(identity, name.clone());
            assert!(
                other.as_ref().is_none_or(|n| n == name),
                "{tag}: {identity:x} is {name} and {other:?}"
            );
            let other = of_mangled.insert(name.clone(), identity);
            assert!(
                other.is_none_or(|i| i == identity),
                "{tag}: {name} is {identity:x} and {other:x?}"
            );
        }
    }
    // Overloads, variants, lambdas and the instances are all there.
    for name in [
        "_ZNKR1S1fEi",
        "_ZNO1S1fEi",
        "_ZN1S1fEl",
        "_Z1hIiEiPT_",
        "_Z1hIiEiT_",
        "_Z6unusedi",
    ] {
        assert!(
            of_mangled.contains_key(name),
            "{tag}: {name} in {:?}",
            of_mangled.keys()
        );
    }
    assert!(told > 20, "{tag}: {told}");
}

fn check_phases(tag: &str, rec: &Invocation, tv: &[Timevar]) {
    let phases = rec.phases();
    let total: u64 = phases.iter().map(|(_, ns)| ns).sum();
    assert_eq!(total, rec.time.wall_ns(), "{tag}: phases do not add up");
    for phase in [Phase::Frontend, Phase::OptimizeCodegen] {
        assert!(
            phases.iter().any(|&(p, ns)| p == phase && ns > 0),
            "{tag}: empty phase {phase:?}: {phases:?}"
        );
    }

    let phase = |p: Phase| phases.iter().find(|(q, _)| *q == p).unwrap().1;
    let timevar = |name: &str| tv.iter().find(|t| t.name == name).map_or(0, |t| t.wall_ns);
    let close = |what: &str, ours: u64, gcc: u64| {
        let diff = ours.abs_diff(gcc);
        let allowed = (gcc * 15 / 100).max(20_000_000);
        assert!(
            diff <= allowed,
            "{tag}: {what}: phases {}ms vs timevars {}ms",
            ours / 1_000_000,
            gcc / 1_000_000
        );
    };
    close(
        "front end",
        phase(Phase::Frontend),
        timevar("phase parsing") + timevar("phase lang. deferred"),
    );
    close(
        "optimization and code generation",
        phase(Phase::Lowering)
            + phase(Phase::Ipa)
            + phase(Phase::LateIpa)
            + phase(Phase::OptimizeCodegen),
        timevar("phase opt and generate"),
    );
}

#[test]
fn plugin_end_to_end() {
    let mut tested = 0;
    for cxx in compilers() {
        if !has_plugin_headers(&cxx) {
            assert!(!require(), "{}: no plugin headers", cxx.display());
            eprintln!("skipping {}: no plugin headers", cxx.display());
            continue;
        }
        check_compiler(&cxx);
        tested += 1;
    }
    assert!(tested > 0 || !require(), "no compiler tested");
}
