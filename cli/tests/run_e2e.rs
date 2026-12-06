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
    let mut cmd = Command::new(binary());
    cmd.env("GNUMONIC_CACHE_DIR", cache);
    cmd
}

/// The program under test: the one cargo built, or a release's.
fn binary() -> PathBuf {
    env::var_os("GNUMONIC_TEST_BINARY")
        .map_or_else(|| env!("CARGO_BIN_EXE_gnumonic").into(), PathBuf::from)
}

fn run(cmd: &mut Command) -> Output {
    cmd.output()
        .unwrap_or_else(|e| panic!("cannot run {cmd:?}: {e}"))
}

fn records(session: &Path) -> Vec<Invocation> {
    let mut result = gnumonic::records::read(session, |heads| vec![true; heads.len()])
        .unwrap()
        .read;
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

/// Without a compiler for the preload library the build runs all the same.
#[test]
fn builds_run_without_the_preload_library() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(gnumonic(&tmp.path().join("cache"))
        .current_dir(tmp.path())
        .env("PATH", tmp.path())
        .args(["--out", "s", "/bin/sh", "-c", "echo out; exit 3"]));
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "out\n");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("gnumonic: nothing will be measured: no C compiler found"),
        "{stderr}"
    );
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

/// HTML report: one file with the pages' answers in it, each one an Arrow
/// IPC stream once decoded.
fn check_html(dir: &Path) {
    let html = run(gnumonic(&dir.join("cache")).current_dir(dir).args([
        "report",
        "--html",
        "--session",
        "session",
    ]));
    assert!(
        html.status.success(),
        "{}",
        String::from_utf8_lossy(&html.stderr)
    );
    let page = fs::read_to_string(dir.join("session/report.html")).unwrap();
    assert!(page.contains("<meta name=\"gnumonic-baked\""));
    let mut answers = 0;
    for part in page.split("data-q=\"").skip(1) {
        let (key, rest) = part.split_once("\">").unwrap();
        let text = &rest[..rest.find('<').unwrap()];
        use base64::Engine;
        let packed = base64::engine::general_purpose::STANDARD
            .decode(text)
            .unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&packed[..]), &mut bytes)
            .unwrap();
        // JSON, as served.
        let json: serde_json::Value =
            serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("{key}: {e}"));
        let ok = match key.split('/').next().unwrap_or_default() {
            "list" => json["rows"].is_array() && json["total"].is_u64(),
            "tree" => json["nodes"][0]["kind"] == "root" && json["what"].is_object(),
            "map" => json["files"].is_array() && json["edges"].is_array(),
            _ => json["columns"].is_array() && json["rows"].is_array(),
        };
        assert!(ok, "{key}: {json}");
        answers += 1;
    }
    // The overview and the lists; no page of one unit.
    assert!(answers > 10, "{answers} answers");
    assert!(!page.contains("data-q=\"unit?unit="));
    for key in ["build", "list/functions", "list/units", "tree/compile"] {
        assert!(page.contains(&format!("data-q=\"{key}")), "{key}");
    }
    // Made again of the same data, the same bytes: rows of the same size are
    // in an order of their own.
    let again = run(gnumonic(&dir.join("cache")).current_dir(dir).args([
        "report",
        "--html",
        "--session",
        "session",
    ]));
    assert!(again.status.success());
    assert!(
        fs::read_to_string(dir.join("session/report.html")).unwrap() == page,
        "the report differs when made again"
    );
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

    // The files read are kept, the system's headers (<vector>) too.
    let stderr = String::from_utf8_lossy(&out.stderr);
    let kept: usize = stderr
        .lines()
        .find_map(|l| l.strip_prefix("gnumonic: ")?.split_once(" files read kept"))
        .and_then(|(n, _)| n.parse().ok())
        .unwrap_or(0);
    assert!(kept > 3, "{stderr}");
    let copies = gnumonic::copies::Copies::load(&dir.join("session")).unwrap();
    let dir = fs::canonicalize(dir).unwrap();
    let dir = dir.as_path();
    assert_eq!(
        copies.text(&dir.join("b.cc")).as_deref(),
        Some("#include <vector>\nint b() { std::vector<int> v(3); return v.size(); }\n")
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

    // After the build there is no report, and the records are compressed.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("3 units recorded"), "{stderr}");
    assert!(!stderr.contains("Slowest units"), "{stderr}");
    let files: Vec<PathBuf> = fs::read_dir(dir.join("session/inv"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 3, "{files:?}");
    let compressed = |p: &PathBuf| p.to_string_lossy().ends_with(".json.gz");
    assert!(files.iter().all(compressed), "{files:?}");
    let report = run(gnumonic(&dir.join("cache")).current_dir(dir).args([
        "report",
        "--top",
        "2",
        "--session",
        "session",
    ]));
    assert!(report.status.success());
    let text = String::from_utf8_lossy(&report.stdout);
    assert!(text.contains("Compile time by phase"), "{text}");
    // GCC's frontend phase as reading files and parsing.
    assert!(
        text.contains("preprocessing") && text.contains("parsing"),
        "{text}"
    );

    // Asked at once by several processes (an agent does), its database is
    // made once, by one of them, and all get the same answer.
    fs::remove_dir_all(dir.join("session/db")).unwrap();
    let asks: Vec<_> = (0..4)
        .map(|_| {
            gnumonic(&dir.join("cache"))
                .current_dir(dir)
                .args([
                    "query",
                    "select count(*) as n from units",
                    "--format",
                    "csv",
                    "--session",
                    "session",
                ])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let answers: Vec<String> = asks
        .into_iter()
        .map(|child| {
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap()
        })
        .collect();
    assert!(answers.iter().all(|a| a == &answers[0]), "{answers:?}");

    // The session's data, queried.
    let query = |sql: &str| -> String {
        let out = run(gnumonic(&dir.join("cache")).current_dir(dir).args([
            "query",
            sql,
            "--format",
            "csv",
            "--session",
            "session",
        ]));
        assert!(
            out.status.success(),
            "{sql}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(
        query("select count(*) as n from scope_source_units"),
        "n\n3\n"
    );
    // Each unit's share of the build's time adds up to the time any ran,
    // rounded per unit.
    let shares = query("select (select sum(share_ns) from units) - busy_ns as d from build");
    let d: i64 = shares.lines().nth(1).unwrap().parse().unwrap();
    assert!(d.abs() <= 3, "{shares}");

    check_html(dir);
    // The same as the records tell.
    let passes: u64 = recs
        .iter()
        .flat_map(|r| r.functions.iter())
        .map(|f| f.passes_ns)
        .sum();
    assert_eq!(
        query("select sum(passes_ns) as n from unit_functions"),
        format!("n\n{passes}\n")
    );
    let functions = query("select name, own_ns, units from function_cost order by own_ns desc");
    assert!(functions.lines().count() > 3, "{functions}");
    // Every function's passes are of a pass of the pipeline, every request of a
    // node of its run.
    assert_eq!(
        query(
            "select count(*) as n from function_passes p left join pass_nodes n on n.pass = p.pass where n.pass is null"
        ),
        "n\n0\n"
    );
    assert_eq!(
        query(
            "select count(*) as n from unit_functions f left join request_nodes r on r.unit = f.unit and r.node = f.request_node where f.request_node is not null and r.node is null"
        ),
        "n\n0\n"
    );
    let schema = run(gnumonic(&dir.join("cache")).arg("schema"));
    let schema = String::from_utf8_lossy(&schema.stdout);
    assert!(
        schema.contains("function_passes:") && schema.contains("function_cost:"),
        "{schema}"
    );
    // Every view answers with all of its columns: the engine can plan a view
    // that it then cannot run whole.
    // First, before the tables: the views, up to their scope.
    let views = schema
        .strip_prefix("VIEWS\n")
        .and_then(|s| s.split("\nSCOPE\n").next())
        .unwrap_or_else(|| panic!("{schema}"));
    let names: Vec<&str> = views
        .lines()
        .filter_map(|l| l.split_once(": ").map(|(n, _)| n))
        .filter(|n| n.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .collect();
    assert!(names.len() > 20, "{names:?}");
    for name in names {
        query(&format!("select * from {name}"));
    }

    check_serve(dir);

    check_scope(dir);

    let session = session_json(&dir.join("session"));
    assert_eq!(session["exit"]["code"], 0);
    assert!(session["end_ns"].as_u64().unwrap() > session["start_ns"].as_u64().unwrap());
    for rec in &recs {
        assert!(rec.time.start_ns >= session["start_ns"].as_u64().unwrap());
        assert!(rec.time.end_ns <= session["end_ns"].as_u64().unwrap());
    }
}

/// The report served: its page, a named query, and what it refuses.
fn check_serve(dir: &Path) {
    use std::io::{BufRead, BufReader, Read, Write};
    let mut child = gnumonic(&dir.join("cache"))
        .current_dir(dir)
        .args(["serve", "--session", "session"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut url = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut url)
        .unwrap();
    let address = url
        .trim()
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    let ask = |method: &str, path: &str, host: &str, body: &str| -> (String, Vec<u8>) {
        let mut stream = std::net::TcpStream::connect(&address).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        let at = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&answer[..at]).into_owned();
        (head, answer[at + 4..].to_vec())
    };
    let (head, page) = ask("GET", "/", &address, "");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(String::from_utf8_lossy(&page).contains("gnumonic-serve"));
    // Gzipped where the client takes it.
    {
        let mut stream = std::net::TcpStream::connect(&address).unwrap();
        write!(
            stream,
            "GET / HTTP/1.1\r\nHost: {address}\r\nAccept-Encoding: gzip, deflate\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        let at = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&answer[..at]).into_owned();
        assert!(head.contains("Content-Encoding: gzip"), "{head}");
        let mut unpacked = String::new();
        flate2::read::GzDecoder::new(&answer[at + 4..])
            .read_to_string(&mut unpacked)
            .unwrap();
        assert_eq!(unpacked.as_bytes(), &page[..]);
    }
    // JSON: the columns, and the rows.
    let (head, rows) = ask("GET", "/api/q/build", &address, "");
    assert!(
        head.starts_with("HTTP/1.1 200") && rows.starts_with(br#"{"columns":["#),
        "{head}"
    );
    // Asked again on the same connection: a browser keeps it.
    {
        let mut stream = std::net::TcpStream::connect(&address).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        for _ in 0..2 {
            write!(
                stream,
                "GET /api/q/build HTTP/1.1\r\nHost: {address}\r\n\r\n"
            )
            .unwrap();
            let mut length = 0;
            let mut status = String::new();
            reader.read_line(&mut status).unwrap();
            assert!(status.starts_with("HTTP/1.1 200"), "{status}");
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header.trim().is_empty() {
                    break;
                }
                if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            assert!(body.starts_with(br#"{"columns":["#));
        }
    }
    // The lists, as the page asks them: a window in an order, of a search.
    for list in [
        "units",
        "functions?sort=name&asc=1&limit=1",
        "functions_code",
        "templates?q=x",
        "headers?in=:beside",
        "request_lines?offset=1",
        "passes",
        "functions/files",
    ] {
        let (head, body) = ask("GET", &format!("/api/list/{list}"), &address, "");
        let body = String::from_utf8_lossy(&body);
        assert!(
            head.starts_with("HTTP/1.1 200") && body.starts_with(['{', '[']),
            "{list}: {head}{body}"
        );
    }
    let (_, body) = ask("GET", "/api/list/functions?limit=1", &address, "");
    let body = String::from_utf8_lossy(&body);
    assert!(
        body.contains("\"total\":") && body.contains("\"rows\":[{"),
        "{body}"
    );
    // The tree of compile time, served: the root, its phases.
    let (head, body) = ask(
        "GET",
        "/api/tree/compile?unit=&below=&depth=1",
        &address,
        "",
    );
    let tree: serde_json::Value =
        serde_json::from_slice(&body).unwrap_or_else(|e| panic!("{head}: {e}"));
    let nodes = tree["nodes"].as_array().unwrap();
    assert_eq!(nodes[0]["kind"], "root");
    assert!(nodes.iter().any(|n| n["id"] == "parse"), "{tree}");
    let (head, _) = ask("GET", "/api/tree/compile?unit=x", &address, "");
    assert!(head.starts_with("HTTP/1.1 400"), "{head}");
    // The map of includes, laid out; around no such file, empty.
    let (head, body) = ask("GET", "/api/map/includes?unit=", &address, "");
    let map: serde_json::Value =
        serde_json::from_slice(&body).unwrap_or_else(|e| panic!("{head}: {e}"));
    assert!(
        map["files"][0]["row"].is_u64() && map["edges"][0]["units"].is_string(),
        "{map}"
    );
    let (_, body) = ask("GET", "/api/map/includes?unit=&around=0", &address, "");
    assert!(
        body.starts_with(b"{\"columns\":0,\"files\":[]"),
        "{}",
        String::from_utf8_lossy(&body)
    );
    // The chains of requests: of no such root, none.
    let (head, body) = ask("GET", "/api/tree/requests?below=line:0:1", &address, "");
    assert!(
        head.starts_with("HTTP/1.1 200") && body.starts_with(b"{\"nodes\":[]"),
        "{head}{}",
        String::from_utf8_lossy(&body)
    );
    // Every named query plans, with the parameters a page gives it.
    for name in [
        "units",
        "timevars?unit=0",
        "unit?unit=0",
        "pass_tree",
        "header?file=0",
        "header_units?file=0",
        "function?function=0",
        "function_units?function=0",
        "function_origins?function=0",
        "function_inlined?function=0&way=into",
        "template?template=0",
        "template_instances?template=0",
        "template_origins?template=0",
        "template_code?template=0",
        "template_inlined?template=0",
        "request_line?file=0&line=1",
        "pass_units?pass=0",
        "pass_functions?pass=0&unit=",
        "pass_nested?pass=0&unit=0",
        "source?file=0",
        "source_text?file=0",
        "source_units?file=0",
        "source_parts?file=0&unit=",
        "source_includes?file=0&unit=0",
        "source_includers?file=0&unit=",
        "function_passes?unit=0&function=0",
    ] {
        let (head, body) = ask("GET", &format!("/api/q/{name}"), &address, "");
        let body = String::from_utf8_lossy(&body);
        assert!(head.starts_with("HTTP/1.1 200"), "{name}: {head}{body}");
    }
    // What the server shapes from is not the pages' to ask.
    let (head, _) = ask("GET", "/api/q/file_groups", &address, "");
    assert!(head.starts_with("HTTP/1.1 400"), "{head}");
    // It plans: the trees of a run (what it read by #include), of a function
    // and of a template, as the lists have them.
    let first = |list: &str, key: &str| -> String {
        let (_, body) = ask("GET", &format!("/api/list/{list}?limit=1"), &address, "");
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        match &json["rows"][0][key] {
            serde_json::Value::String(s) => s.clone(),
            v => v.to_string(),
        }
    };
    for below in [
        format!("compile?unit={}&below=pre&depth=1", first("units", "unit")),
        format!(
            "requests?below=function:{}&depth=1",
            first("functions", "function")
        ),
        format!(
            "requests?below=template:{}&depth=1",
            first("templates", "template")
        ),
    ] {
        let (head, body) = ask("GET", &format!("/api/tree/{below}"), &address, "");
        assert!(
            head.starts_with("HTTP/1.1 200"),
            "{below}: {head}{}",
            String::from_utf8_lossy(&body)
        );
    }
    let (head, _) = ask("GET", "/api/q/build", "example.com", "");
    assert!(head.starts_with("HTTP/1.1 403"), "{head}");
    child.kill().unwrap();
    child.wait().unwrap();
}

/// Reports of a part of a build with a.cc, b.cc and c.cc.
fn check_scope(dir: &Path) {
    let gnumonic = |args: &[&str]| {
        let out = run(gnumonic(&dir.join("cache"))
            .current_dir(dir)
            .args(args)
            .args(["--session", "session"]));
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (out.status.success(), text(&out.stdout), text(&out.stderr))
    };
    let (ok, sources, _) = gnumonic(&["sources"]);
    assert!(ok && sources.starts_with("3 units, "), "{sources}");
    for name in ["  a.cc  ", "  b.cc  ", "  c.cc  "] {
        assert!(sources.contains(name), "{sources}");
    }
    assert!(!gnumonic(&["sources", "--scope", "nothing"]).0);

    let (ok, text, err) = gnumonic(&[
        "report", "--scope", "a.cc", "--scope", "b.cc", "--scope", "nothing", "--except", "b.cc",
    ]);
    assert!(ok, "{err}");
    assert!(text.starts_with("Report of a.cc, b.cc, nothing except b.cc\n"));
    assert!(text.contains(": 1 of 3 units with GCC "), "{text}");
    assert!(text.contains("Not in this report: 2 units"));
    assert_eq!(err, "gnumonic: no compiled source is in nothing\n");

    let (ok, text, _) = gnumonic(&["report", "--except", "b.cc", "--brief", "--out", "r.txt"]);
    assert!(ok && text.is_empty());
    let text = fs::read_to_string(dir.join("r.txt")).unwrap();
    assert!(text.contains(": 2 of 3 units with GCC "), "{text}");

    let (ok, path, _) = gnumonic(&["report", "--scope", "a.cc", "--html", "--out", "a.html"]);
    assert!(ok && path == "a.html\n");
    // The answers asked ahead: each gzipped JSON, by its key.
    let page = fs::read_to_string(dir.join("a.html")).unwrap();
    assert!(page.contains("<meta name=\"gnumonic-baked\""));
    let answer = |key: &str| -> Vec<u8> {
        let start = format!("data-q=\"{key}\">");
        let at = page.find(&start).unwrap_or_else(|| panic!("no {key}")) + start.len();
        let text = &page[at..at + page[at..].find('<').unwrap()];
        use base64::Engine;
        let packed = base64::engine::general_purpose::STANDARD
            .decode(text)
            .unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&packed[..]), &mut bytes)
            .unwrap();
        bytes
    };
    assert!(answer("build").starts_with(br#"{"columns":["#));
    assert!(answer("tree/compile").starts_with(b"{\"nodes\":[{"));

    let (ok, units, err) = gnumonic(&[
        "query",
        "select count(*) as n from scope_source_units",
        "--scope",
        "c.cc",
        "--format",
        "csv",
    ]);
    assert!(ok && units == "n\n1\n", "{units}{err}");

    let (ok, _, err) = gnumonic(&["report", "--scope", "nothing"]);
    assert!(
        !ok && err.contains("no compiled source is in nothing"),
        "{err}"
    );
    let (ok, _, err) = gnumonic(&["report", "--scope", "session"]);
    assert!(!ok && err.contains("use --session session"), "{err}");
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
                    cmd.args(["--out", session, "--compiler"])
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

/// What CMake compiles to find out about the compiler is told from the project.
fn check_cmake(cxx: &Path) {
    let Some(cmake) = resolve(Path::new("cmake")) else {
        eprintln!("skipping CMake check: cmake not installed");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("CMakeLists.txt"),
        "cmake_minimum_required(VERSION 3.16)\n\
         project(p CXX)\n\
         include(CheckCXXSourceCompiles)\n\
         check_cxx_source_compiles(\"int main() { return 0; }\" WORKS)\n\
         try_compile(PROBED ${CMAKE_BINARY_DIR}/probe ${CMAKE_SOURCE_DIR}/src/a.cc)\n\
         include(CheckIPOSupported)\n\
         check_ipo_supported(RESULT IPO OUTPUT LOG LANGUAGES CXX)\n\
         add_library(a STATIC src/a.cc)\n\
         target_precompile_headers(a PRIVATE <vector>)\n",
    )
    .unwrap();
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("src/a.cc"), "int main() { return 0; }\n").unwrap();
    fs::create_dir(dir.join("build")).unwrap();
    let script = format!(
        "'{0}' -G 'Unix Makefiles' .. && '{0}' --build .",
        cmake.display()
    );
    let out = run(gnumonic(&dir.join("cache"))
        .current_dir(dir.join("build"))
        .env("CXX", cxx)
        .args(["--out", "../session", "--compiler"])
        .arg(cxx)
        .args(["sh", "-c", &script]));
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let mut recs = records(&dir.join("session"));
    let runs = recs.len();
    recs.retain(|r| !gnumonic::checks::is_check(&r.process.cwd));
    let checks = runs - recs.len();
    // The precompiled header is made in CMakeFiles, but for the project.
    let inputs: Vec<_> = recs
        .iter()
        .filter_map(|r| r.unit.main_input.as_deref())
        .collect();
    assert_eq!(inputs.len(), 2, "{inputs:?}");
    for name in ["cmake_pch.hxx.cxx", "a.cc"] {
        assert!(inputs.iter().any(|i| i.ends_with(name)), "{inputs:?}");
    }
    // The compiler's identity and ABI, the check, the probe, and those of IPO.
    assert!(checks >= 6, "{checks}");
    let report = |args: &[&str]| {
        let out = run(gnumonic(&dir.join("cache"))
            .current_dir(dir)
            .args(["report", "--brief"])
            .args(args)
            .args(["--session", "session"]));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let text = report(&[]);
    assert!(text.contains(": 2 units with GCC "), "{text}");
    assert!(text.contains("Configure checks: "), "{text}");
    let text = report(&["--configure-checks"]);
    let all = format!(": {} units", runs);
    assert!(text.contains(&all), "{text}");
    assert!(!text.contains("Configure checks: "), "{text}");

    // It is in a report of those that use it, wherever it is, and only once.
    for args in [&["--scope", "src"][..], &["--except", "build"]] {
        let text = report(args);
        assert!(
            text.contains(", and 1 precompiled header used there\n"),
            "{text}"
        );
        assert!(text.contains(": 2 of 2 units with GCC "), "{text}");
    }
    let text = report(&["--scope", "src", "--scope", "build"]);
    assert!(text.starts_with("Report of src, build\n"), "{text}");
    assert!(text.contains(": 2 of 2 units with GCC "), "{text}");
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
    let report =
        run(gnumonic(&dir.join("cache"))
            .current_dir(dir)
            .args(["report", "--session", "miss"]));
    assert!(String::from_utf8_lossy(&report.stdout).contains("ccache is in use"));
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
        let mut cmd = Command::new(binary());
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
        check_cmake(&cxx);
        check_one_place(&cxx);
        tested += 1;
    }
    assert!(tested > 0 || !require, "no compiler tested");
}
