// SPDX-License-Identifier: Apache-2.0
//
// Text report of a session summary: what made the build slow, at a glance.

use std::fmt::Write;

use crate::summary::{SessionExit, Summary};

pub struct Options {
    /// Rows per section.
    pub top: usize,
    /// Include the experimental shared-causes sections.
    pub causes: bool,
}

pub fn render(summary: &Summary, options: &Options) -> String {
    let mut out = String::new();
    let b = &summary.build;
    let top = options.top.max(1);

    let exit = match &summary.exit {
        Some(SessionExit::Code(0)) => "succeeded".to_owned(),
        Some(SessionExit::Code(code)) => format!("failed with exit code {code}"),
        Some(SessionExit::Signal(sig)) => format!("was killed by signal {sig}"),
        None => "did not finish".to_owned(),
    };
    let _ = writeln!(
        out,
        "Build {exit} in {}; {} compiler run{}{} on {} CPU{}",
        duration(b.wall_ns),
        b.compiler_runs,
        plural(b.compiler_runs),
        if b.failed_runs > 0 {
            format!(" ({} with errors)", b.failed_runs)
        } else {
            String::new()
        },
        b.cpus,
        plural(b.cpus),
    );

    if b.compiler_runs == 0 {
        let _ = writeln!(
            out,
            "\nNo compiler runs were recorded. The build may have had nothing to compile, may use \
             a GCC that gnumonic did not find (pass --compiler PATH), or may not pass the \
             environment on to the compiler."
        );
        unmeasured(&mut out, summary);
        return out;
    }

    let _ = writeln!(
        out,
        "  compilers: {} in total ({} CPU); {:.1} running on average while compiling (max {})",
        duration(b.compiler_wall_ns),
        duration(b.compiler_cpu_ns),
        b.average_parallelism,
        b.max_parallelism,
    );
    if b.gc_ns > 0 {
        let _ = writeln!(
            out,
            "  garbage collection: {} ({} of compiler time; not counted in passes)",
            duration(b.gc_ns),
            percent(b.gc_ns, b.compiler_wall_ns),
        );
    }
    let _ = writeln!(
        out,
        "  memory: up to {} per compiler, up to {} at once (sum of concurrent peaks)",
        bytes(b.max_peak_rss_bytes),
        bytes(b.max_concurrent_rss_bytes),
    );

    // Translation units.
    let _ = writeln!(out, "\nSlowest translation units");
    let rows: Vec<Vec<String>> = summary
        .units
        .iter()
        .take(top)
        .map(|u| {
            let frontend = u
                .phases
                .iter()
                .find(|(p, _)| p == "frontend")
                .map_or(0, |(_, ns)| *ns);
            vec![
                format!("{}{}", u.source, if u.errors { " (errors)" } else { "" }),
                duration(u.wall_ns),
                percent(u.attributed_ns, b.wall_ns),
                percent(frontend, u.wall_ns),
                bytes(u.peak_rss_bytes),
                u.top_pass
                    .as_ref()
                    .map(|(name, ns)| format!("{name} {}", duration(*ns)))
                    .unwrap_or_default(),
            ]
        })
        .collect();
    table(
        &mut out,
        &["unit", "wall", "share*", "frontend", "peak RSS", "top pass"],
        &[false, true, true, true, true, false],
        &rows,
    );
    let _ = writeln!(
        out,
        "  * estimated share of the build's wall time: each instant is divided among the \
         compilers running then"
    );

    // Phases.
    let _ = writeln!(out, "\nCompile time by phase (all units)");
    let rows: Vec<Vec<String>> = summary
        .phases
        .iter()
        .filter(|p| p.ns * 100 >= b.compiler_wall_ns.max(1))
        .map(|p| {
            vec![
                p.name.clone(),
                percent(p.ns, b.compiler_wall_ns),
                duration(p.ns),
                phase_description(&p.name).to_owned(),
            ]
        })
        .collect();
    table(
        &mut out,
        &["phase", "share", "time", ""],
        &[false, true, true, false],
        &rows,
    );

    // GCC timevars.
    if summary.timevar_units > 0 {
        let _ = writeln!(
            out,
            "\nGCC timevars ({} of {} units; categories overlap)",
            summary.timevar_units, b.compiler_runs
        );
        let rows: Vec<Vec<String>> = summary
            .timevars
            .iter()
            .take(top)
            .map(|t| {
                vec![
                    t.name.trim_start_matches('|').to_owned(),
                    percent(t.wall_ns, b.compiler_wall_ns),
                    duration(t.wall_ns),
                ]
            })
            .collect();
        table(
            &mut out,
            &["timevar", "share", "time"],
            &[false, true, true],
            &rows,
        );
    } else if b.compiler_runs > 0 {
        let _ = writeln!(
            out,
            "\n(GCC timevars were not collected; they are on by default from GCC 15, or use \
             --timevars=on at roughly twice the compile time with older GCC)"
        );
    }

    // Passes.
    let _ = writeln!(out, "\nHottest optimization passes (self time, all units)");
    let rows: Vec<Vec<String>> = summary
        .passes
        .iter()
        .take(top)
        .map(|p| {
            vec![
                p.name.clone(),
                percent(p.self_ns, b.compiler_wall_ns),
                duration(p.self_ns),
                format!("{} unit{}", p.units, plural(p.units)),
            ]
        })
        .collect();
    table(
        &mut out,
        &["pass", "share", "time", "in"],
        &[false, true, true, false],
        &rows,
    );

    // Functions.
    let fs = &summary.functions;
    if !fs.functions.is_empty() {
        let _ = writeln!(
            out,
            "\nMost expensive functions (optimization pass time, all units)"
        );
        let rows: Vec<Vec<String>> = fs
            .functions
            .iter()
            .take(top)
            .map(|f| {
                vec![
                    abbreviate_templates(&f.name, MAX_NAME),
                    duration(f.passes_ns),
                    f.units.to_string(),
                    short_location(&f.location).to_owned(),
                ]
            })
            .collect();
        table(
            &mut out,
            &["function", "time", "units", "defined at"],
            &[false, true, true, false],
            &rows,
        );
    }

    // Repeated compilation of the same functions.
    let mut repeated: Vec<_> = fs.groups.iter().filter(|g| g.repeated_ns > 0).collect();
    repeated.sort_by_key(|t| std::cmp::Reverse(t.repeated_ns));
    let repeated_total: u64 = fs.functions.iter().map(|f| f.repeated_ns).sum();
    if repeated_total > 0 {
        let _ = writeln!(
            out,
            "\nCompiled again and again: {} of optimization time ({}) repeats work done in another unit",
            duration(repeated_total),
            percent(repeated_total, b.compiler_wall_ns),
        );
        let rows: Vec<Vec<String>> = repeated
            .iter()
            .take(top)
            .map(|t| {
                vec![
                    abbreviate_templates(&t.name, MAX_NAME),
                    duration(t.repeated_ns),
                    t.units.to_string(),
                    t.instances.to_string(),
                    short_location(&t.file).to_owned(),
                ]
            })
            .collect();
        table(
            &mut out,
            &[
                "function or template",
                "repeated",
                "units",
                "instances",
                "defined in",
            ],
            &[false, true, true, true, false],
            &rows,
        );
        let _ = writeln!(
            out,
            "  inline functions and template instances are compiled by every unit using them; \
             explicit instantiation (extern template) or moving definitions out of headers \
             compiles them once"
        );
    }

    if options.causes {
        render_causes(&mut out, summary, top);
    }

    unmeasured(&mut out, summary);
    if !summary.unreadable_records.is_empty() {
        let _ = writeln!(
            out,
            "\n{} record(s) could not be read (compiler crashed or was killed?)",
            summary.unreadable_records.len()
        );
    }
    out
}

fn render_causes(out: &mut String, summary: &Summary, top: usize) {
    let fs = &summary.functions;
    let b = &summary.build;
    let _ = writeln!(
        out,
        "\n=== Experimental ===\n\nTemplates by optimization time of their instances (all units)"
    );
    let rows: Vec<Vec<String>> = fs
        .groups
        .iter()
        .filter(|g| g.is_template)
        .take(top)
        .map(|t| {
            vec![
                abbreviate_templates(&t.name, MAX_NAME),
                duration(t.passes_ns),
                percent(t.impact_ns, b.wall_ns),
                t.units.to_string(),
                t.instances.to_string(),
                short_location(&t.file).to_owned(),
            ]
        })
        .collect();
    table(
        out,
        &[
            "template",
            "time",
            "impact*",
            "units",
            "instances",
            "defined in",
        ],
        &[false, true, true, true, true, false],
        &rows,
    );
    let _ = writeln!(out, "  * share of the build's wall time");

    let _ = writeln!(
        out,
        "\nMost included headers (preprocessing time; run `gnumonic headers` to measure their cost)"
    );
    let rows: Vec<Vec<String>> = summary
        .causes
        .includes
        .iter()
        .filter(|h| h.included_by_project)
        .take(top)
        .map(|h| {
            vec![
                h.path.clone(),
                h.units_including.to_string(),
                duration(h.preprocess_ns),
                h.bytes.map(bytes_short).unwrap_or_default(),
            ]
        })
        .collect();
    table(
        out,
        &["header", "units", "preprocessing", "size"],
        &[false, true, true, true],
        &rows,
    );
}

fn bytes_short(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MiB", n as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KiB", n.div_ceil(1024))
    }
}

fn unmeasured(out: &mut String, summary: &Summary) {
    if summary.ccache {
        let _ = writeln!(
            out,
            "\nccache is in use: units served from its cache were not compiled and are not in \
             this report (CCACHE_DISABLE=1 measures every unit)"
        );
    }
    for u in &summary.unmeasured_compilers {
        let _ = writeln!(
            out,
            "\nNot measured: GCC {} ({}): {}",
            u.version, u.target, u.reason
        );
    }
}

fn phase_description(name: &str) -> &'static str {
    match name {
        "setup" => "compiler start-up",
        "frontend" => "preprocessing, parsing, template instantiation",
        "lowering" => "gimplification and lowering",
        "ipa" => "early optimizations, interprocedural analysis",
        "late_ipa" => "late interprocedural passes",
        "optimize_codegen" => "optimization and code generation per function",
        "output" => "assembly and debug info output",
        "finish" => "shutdown",
        _ => "",
    }
}

/// Keep the file name and line of a location ("/usr/include/c++/13/bits/stl_map.h:524"
/// -> "stl_map.h:524").
fn short_location(location: &str) -> &str {
    location.rsplit('/').next().unwrap_or(location)
}

const MAX_NAME: usize = 48;

/// Shorten a C++ name by collapsing template argument lists, outermost
/// first, until it fits: "std::vector<int, std::allocator<int> >::push_back"
/// becomes "std::vector<...>::push_back".
fn abbreviate_templates(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_owned();
    }
    let mut out = String::new();
    let mut depth = 0usize;
    for c in name.chars() {
        match c {
            '<' => {
                if depth == 0 {
                    out.push_str("<...");
                }
                depth += 1;
            }
            '>' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    out.push('>');
                }
            }
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    if out.chars().count() <= max {
        return out;
    }
    let head: String = out.chars().take(max - 3).collect();
    format!("{head}...")
}

fn table(out: &mut String, header: &[&str], right: &[bool], rows: &[Vec<String>]) {
    const MAX_FIRST: usize = MAX_NAME;
    let mut widths: Vec<usize> = header.iter().map(|h| h.chars().count()).collect();
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r[0] = truncate_front(&r[0], MAX_FIRST);
            r
        })
        .collect();
    for row in &rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }
    let line = |cells: &[String]| {
        let mut s = String::from(" ");
        for (i, cell) in cells.iter().enumerate() {
            let pad = widths[i] - cell.chars().count();
            s.push(' ');
            if right[i] {
                s.push_str(&" ".repeat(pad));
                s.push_str(cell);
            } else {
                s.push_str(cell);
                if i + 1 < cells.len() {
                    s.push_str(&" ".repeat(pad));
                }
            }
            s.push(' ');
        }
        s.trim_end().to_owned()
    };
    let header: Vec<String> = header.iter().map(|h| h.to_string()).collect();
    let _ = writeln!(out, "{}", line(&header));
    for row in &rows {
        let _ = writeln!(out, "{}", line(row));
    }
}

/// Shorten from the front, keeping the end (the file name of a path).
fn truncate_front(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    let tail: String = s.chars().skip(n - (max - 3)).collect();
    format!("...{tail}")
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

pub fn duration(ns: u64) -> String {
    let ms = ns as f64 / 1e6;
    if ms < 1.0 {
        format!("{:.2} ms", ms)
    } else if ms < 1000.0 {
        format!("{:.0} ms", ms)
    } else if ms < 60_000.0 {
        format!("{:.2} s", ms / 1000.0)
    } else {
        let secs = (ms / 1000.0).round() as u64;
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

pub fn bytes(n: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    let mib = n as f64 / MIB;
    if mib >= 1024.0 {
        format!("{:.1} GiB", mib / 1024.0)
    } else {
        format!("{:.0} MiB", mib)
    }
}

fn percent(part: u64, whole: u64) -> String {
    if whole == 0 {
        return "-".to_owned();
    }
    format!("{:.1}%", part as f64 * 100.0 / whole as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration(500_000), "0.50 ms");
        assert_eq!(duration(12_400_000), "12 ms");
        assert_eq!(duration(3_070_000_000), "3.07 s");
        assert_eq!(duration(125_000_000_000), "2m 05s");
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(95 * 1024 * 1024), "95 MiB");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024 / 2), "1.5 GiB");
    }

    #[test]
    fn template_arguments_are_collapsed() {
        assert_eq!(abbreviate_templates("work<20>", 48), "work<20>");
        assert_eq!(
            abbreviate_templates(
                "std::vector<Item<0>, std::allocator<Item<0> > >::_M_realloc_insert<const Item<0>&>",
                40
            ),
            "std::vector<...>::_M_realloc_insert<...>"
        );
        assert_eq!(abbreviate_templates(&"x".repeat(60), 10), "xxxxxxx...");
    }

    #[test]
    fn truncation_keeps_the_end() {
        assert_eq!(truncate_front("abcdefghij", 8), "...fghij");
        assert_eq!(truncate_front("short", 8), "short");
    }
}
