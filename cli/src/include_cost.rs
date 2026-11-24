// SPDX-License-Identifier: Apache-2.0
//
// `gnumonic headers`: measure what compiling a header on its own costs.
//
// Experimental. For each candidate header, a file containing only
// `#include "<header>"` is compiled with -fsyntax-only, using the exact
// compiler command of a unit that includes it, and an empty file is compiled
// the same way. The difference is the header's standalone cost. It says nothing
// exact about removing the include from a unit: what the header contains can
// depend on the includes and macros before it, the flags are those of one unit,
// and headers it pulls in may be included by others too, so the costs of
// headers overlap and do not add up.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::invocation::Invocation;
use crate::report::{bytes, duration};
use crate::summary;

pub struct Args {
    pub session: Option<PathBuf>,
    /// Number of headers to measure.
    pub top: usize,
    /// Compilations per measurement; the fastest is kept.
    pub runs: usize,
}

/// One header's measurement, as saved in include-cost.json.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Measurement {
    pub header: String,
    pub units_including: usize,
    /// Wall time of compiling the header alone minus an empty file.
    pub standalone_ns: Option<u64>,
    /// Peak RSS of compiling the header alone.
    pub peak_rss_bytes: Option<u64>,
    /// Why there is no measurement (e.g. the header does not compile alone).
    pub error: Option<String>,
}

/// Measurements saved by an earlier `gnumonic headers`, if any.
pub fn load(dir: &Path) -> Vec<Measurement> {
    fs::read(dir.join("include-cost.json"))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

pub fn run(args: Args) -> Result<()> {
    let dir = match args.session {
        Some(dir) => dir,
        None => summary::latest_session(&std::env::current_dir()?)?,
    };
    let (info, records, unreadable) = summary::load(&dir)?;
    let summary = summary::summarize(&info, &records, unreadable);
    // Includes the project controls, by the preprocessing time below them.
    let candidates: Vec<_> = summary
        .causes
        .includes
        .iter()
        .filter(|h| h.included_by_project)
        .take(args.top)
        .collect();
    if candidates.is_empty() {
        bail!("the session has no include information (no C/C++ units recorded)");
    }

    let work = dir.join("include-cost");
    fs::create_dir_all(&work).with_context(|| format!("cannot create {}", work.display()))?;
    let empty = work.join("empty.cc");
    fs::write(&empty, "\n")?;

    let mut baselines: std::collections::HashMap<usize, Result<Sample, String>> =
        Default::default();
    let mut results = Vec::new();
    eprintln!(
        "gnumonic: compiling {} header(s) alone, {} run(s) each...",
        candidates.len(),
        args.runs
    );
    for (n, header) in candidates.iter().enumerate() {
        let record = &records[header.example_unit];
        let measurement = (|| -> std::result::Result<(u64, u64), String> {
            let base = compile_args(record)?;
            let baseline = baselines
                .entry(header.example_unit)
                .or_insert_with(|| measure(record, &base, &empty, &work, args.runs))
                .clone()?;
            let source = work.join(format!("h{n}.cc"));
            fs::write(&source, format!("#include \"{}\"\n", header.absolute_path))
                .map_err(|e| e.to_string())?;
            let sample = measure(record, &base, &source, &work, args.runs)?;
            Ok((
                sample.wall_ns.saturating_sub(baseline.wall_ns),
                sample.peak_rss_bytes,
            ))
        })();
        results.push(match measurement {
            Ok((ns, rss)) => Measurement {
                header: header.path.clone(),
                units_including: header.units_including,
                standalone_ns: Some(ns),
                peak_rss_bytes: Some(rss),
                error: None,
            },
            Err(error) => Measurement {
                header: header.path.clone(),
                units_including: header.units_including,
                standalone_ns: None,
                peak_rss_bytes: None,
                error: Some(error),
            },
        });
    }

    fs::write(
        dir.join("include-cost.json"),
        serde_json::to_vec_pretty(&results)?,
    )?;

    let mut sorted: Vec<&Measurement> = results.iter().collect();
    sorted.sort_by_key(|m| {
        std::cmp::Reverse(m.standalone_ns.unwrap_or(0) * m.units_including as u64)
    });
    println!("Cost of compiling each header on its own (experimental; costs overlap)");
    println!(
        "  {:<56} {:>6} {:>10} {:>12} {:>9}",
        "header", "units", "alone", "x units", "peak RSS"
    );
    for m in sorted {
        let name = truncate_front(&m.header, 56);
        match (m.standalone_ns, &m.error) {
            (Some(ns), _) => println!(
                "  {:<56} {:>6} {:>10} {:>12} {:>9}",
                name,
                m.units_including,
                duration(ns),
                duration(ns * m.units_including as u64),
                m.peak_rss_bytes.map(bytes).unwrap_or_default()
            ),
            (None, Some(err)) => println!(
                "  {:<56} {:>6}  not measured: {}",
                name, m.units_including, err
            ),
            (None, None) => {}
        }
    }
    println!("\nSession: {}", dir.display());
    Ok(())
}

#[derive(Debug, Clone)]
struct Sample {
    wall_ns: u64,
    peak_rss_bytes: u64,
}

/// The unit's compiler-proper command without its input, outputs and
/// anything with side effects, plus -fsyntax-only. Returns the arguments
/// after argv[0].
fn compile_args(record: &Invocation) -> std::result::Result<Vec<String>, String> {
    let argv = &record.process.argv;
    let input = record
        .unit
        .main_input
        .as_deref()
        .filter(|i| !i.is_empty() && *i != "-")
        .ok_or("the unit has no input file")?;
    if argv.iter().any(|a| a == "-fpreprocessed") {
        return Err("the unit was compiled from preprocessed input".to_owned());
    }
    // Options whose next argument is a file or name to drop with them.
    const WITH_VALUE: &[&str] = &[
        "-o",
        "-MD",
        "-MMD",
        "-MF",
        "-MT",
        "-MQ",
        "-dumpdir",
        "-dumpbase",
        "-dumpbase-ext",
        "-auxbase",
        "-auxbase-strip",
        "-aux-info",
    ];
    const SINGLE: &[&str] = &["-M", "-MM", "-MP", "-MG", "-fsyntax-only", "-ftime-report"];
    const PREFIXES: &[&str] = &[
        "-fplugin=",
        "-fplugin-arg-",
        "-fdeps-",
        "-fdump-",
        "-fcallgraph-info",
        "-fstack-usage",
        "-fmodule-mapper=",
    ];
    let mut out = Vec::new();
    let mut i = 1;
    while i < argv.len() {
        let a = &argv[i];
        if WITH_VALUE.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        if a == input || SINGLE.contains(&a.as_str()) || PREFIXES.iter().any(|p| a.starts_with(p)) {
            i += 1;
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    out.extend([
        "-fsyntax-only".to_owned(),
        "-o".to_owned(),
        "/dev/null".to_owned(),
    ]);
    Ok(out)
}

fn measure(
    record: &Invocation,
    args: &[String],
    source: &Path,
    work: &Path,
    runs: usize,
) -> std::result::Result<Sample, String> {
    let program = record
        .process
        .argv
        .first()
        .ok_or("no compiler in the record")?;
    let log = work.join("last-error.txt");
    let mut best: Option<Sample> = None;
    for _ in 0..runs.max(1) {
        let stderr = fs::File::create(&log).map_err(|e| e.to_string())?;
        let start = Instant::now();
        let child = Command::new(program)
            .args(args)
            .arg(source)
            .current_dir(&record.process.cwd)
            .env_remove("LD_PRELOAD")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr)
            .spawn()
            .map_err(|e| format!("cannot run {program}: {e}"))?;
        let (status, rss) = wait_with_rusage(child.id() as libc::pid_t)?;
        let wall_ns = start.elapsed().as_nanos() as u64;
        if status != 0 {
            let text = fs::read_to_string(&log).unwrap_or_default();
            let first = text
                .lines()
                .find(|l| l.contains("error"))
                .or_else(|| text.lines().next())
                .unwrap_or("compiler failed");
            return Err(format!("does not compile alone ({})", first.trim()));
        }
        if best.as_ref().is_none_or(|b| wall_ns < b.wall_ns) {
            best = Some(Sample {
                wall_ns,
                peak_rss_bytes: rss,
            });
        }
    }
    Ok(best.unwrap())
}

/// wait4: exit status and peak RSS of the child.
fn wait_with_rusage(pid: libc::pid_t) -> std::result::Result<(i32, u64), String> {
    let mut status = 0;
    // SAFETY: rusage is plain data filled by wait4.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    loop {
        let r = unsafe { libc::wait4(pid, &mut status, 0, &mut usage) };
        if r == pid {
            break;
        }
        if r < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    let code = if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else {
        128 + libc::WTERMSIG(status)
    };
    Ok((code, usage.ru_maxrss as u64 * 1024))
}

fn truncate_front(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    let tail: String = s.chars().skip(n - (max - 3)).collect();
    format!("...{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_effects_are_removed_from_the_command() {
        let value = serde_json::json!({
            "schema": crate::invocation::SCHEMA,
            "gcc": {"version": "13.3.0"},
            "process": {"pid": 1, "ppid": 0, "cwd": "/b", "argv": [
                "/usr/libexec/cc1plus", "-quiet", "-I", "/p/include", "-MD", "x.d", "-MF", "x.o.d",
                "-MT", "x.o", "-D", "NDEBUG", "/p/src/a.cc", "-dumpdir", "d/", "-dumpbase", "a.cc",
                "-dumpbase-ext", ".cc", "-O2", "-o", "/tmp/cc.s", "-fplugin=/c/gnumonic.so",
                "-fplugin-arg-gnumonic-out=/s"
            ]},
            "unit": {"main_input": "/p/src/a.cc"},
            "time": {"start_ns": 0, "end_ns": 1, "user_ns": 0, "sys_ns": 0},
            "memory": {"peak_rss_bytes": 0},
            "timevars": null, "passes": [], "functions": {"list": [], "files": []},
            "status": {"errors": false},
            "diagnostics": {"markers_without_pass": 0, "stale_pass_frames": 0, "timer_owned": false, "finish_ns": 0}
        });
        let record = Invocation::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(
            compile_args(&record).unwrap(),
            [
                "-quiet",
                "-I",
                "/p/include",
                "-D",
                "NDEBUG",
                "-O2",
                "-fsyntax-only",
                "-o",
                "/dev/null"
            ]
        );
    }
}
