// SPDX-License-Identifier: Apache-2.0
//
// Text reports of a session summary.
//
// The reports show measured data at two levels of detail and make no
// judgements: no thresholds pick what to show and no advice is given, since
// rules written for the projects we imagine would mislead on others. Rows are
// ordered by value, and every number says what was measured.
//
//   overview  printed after the build: the build as a whole and the top few
//             units and repeated functions
//   details   `gnumonic report`: every section, N rows each

use std::fmt::Write;

use crate::include_cost::Measurement;
use crate::summary::{SessionExit, Summary, UnitStats};

pub struct Options {
    /// Rows per section.
    pub top: usize,
    /// Results of `gnumonic headers`, shown next to the included headers.
    pub include_costs: Vec<Measurement>,
}

/// The overview printed after a build.
pub fn render_overview(summary: &Summary) -> String {
    let mut out = String::new();
    build_section(&mut out, summary);
    if summary.build.compiler_runs == 0 {
        notes(&mut out, summary);
        return out;
    }
    units_section(&mut out, summary, 5);
    repeated_section(&mut out, summary, 3);
    notes(&mut out, summary);
    out
}

/// Every section, `options.top` rows each.
pub fn render_details(summary: &Summary, options: &Options) -> String {
    let mut out = String::new();
    let top = options.top.max(1);
    build_section(&mut out, summary);
    if summary.build.compiler_runs == 0 {
        notes(&mut out, summary);
        return out;
    }
    units_section(&mut out, summary, top);
    phases_section(&mut out, summary);
    timevars_section(&mut out, summary, top);
    passes_section(&mut out, summary, top);
    functions_section(&mut out, summary, top);
    repeated_section(&mut out, summary, top);
    templates_section(&mut out, summary, top);
    headers_section(&mut out, summary, &options.include_costs, top);
    notes(&mut out, summary);
    out
}

// ---------------------------------------------------------------------------
// Sections

fn build_section(out: &mut String, summary: &Summary) {
    let b = &summary.build;
    let exit = match &summary.exit {
        Some(SessionExit::Code(0)) => "succeeded".to_owned(),
        Some(SessionExit::Code(code)) => format!("failed with exit code {code}"),
        Some(SessionExit::Signal(sig)) => format!("was killed by signal {sig}"),
        None => "did not finish".to_owned(),
    };
    let _ = writeln!(
        out,
        "Build {exit} in {}: {} compiler run{}{} on {} CPU{}",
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
        let _ = writeln!(out, "  no compiler runs were recorded");
        return;
    }

    let mut rows: Vec<Vec<String>> = Vec::new();
    rows.push(vec![
        "compilers running".into(),
        format!(
            "{} of the build, {:.1} at once on average (max {})",
            percent(b.compiler_busy_ns, b.wall_ns),
            b.average_parallelism,
            b.max_parallelism
        ),
    ]);
    if let Some(u) = summary.units.first() {
        rows.push(vec![
            "longest unit".into(),
            format!(
                "{}, {} ({} of the build)",
                unit_name(u),
                duration(u.wall_ns),
                percent(u.wall_ns, b.wall_ns)
            ),
        ]);
    }
    let phase = |names: &[&str]| -> u64 {
        summary
            .phases
            .iter()
            .filter(|p| names.contains(&p.name.as_str()))
            .map(|p| p.ns)
            .sum()
    };
    let frontend = phase(&["frontend"]);
    let backend = phase(&["lowering", "ipa", "late_ipa", "optimize_codegen"]);
    let other = b.compiler_wall_ns.saturating_sub(frontend + backend);
    rows.push(vec![
        "compile time".into(),
        format!(
            "{} in total ({} CPU): front end {}, optimization and code generation {}, other {}",
            duration(b.compiler_wall_ns),
            duration(b.compiler_cpu_ns),
            percent(frontend, b.compiler_wall_ns),
            percent(backend, b.compiler_wall_ns),
            percent(other, b.compiler_wall_ns)
        ),
    ]);
    let repeated: u64 = summary
        .functions
        .functions
        .iter()
        .map(|f| f.repeated_ns)
        .sum();
    rows.push(vec![
        "repeated".into(),
        format!(
            "{} ({} of compile time) optimizes functions that another unit also optimizes",
            duration(repeated),
            percent(repeated, b.compiler_wall_ns)
        ),
    ]);
    if b.gc_ns > 0 {
        rows.push(vec![
            "garbage collection".into(),
            format!(
                "{} ({} of compile time)",
                duration(b.gc_ns),
                percent(b.gc_ns, b.compiler_wall_ns)
            ),
        ]);
    }
    rows.push(vec![
        "memory".into(),
        format!(
            "up to {} per compiler, up to {} at once (sum of concurrent peaks)",
            bytes(b.max_peak_rss_bytes),
            bytes(b.max_concurrent_rss_bytes)
        ),
    ]);
    plain_rows(out, &rows);
}

fn units_section(out: &mut String, summary: &Summary, top: usize) {
    let b = &summary.build;
    let _ = writeln!(out, "\nSlowest units");
    let rows: Vec<Vec<String>> = summary
        .units
        .iter()
        .take(top)
        .map(|u| {
            let phase = |name: &str| {
                u.phases
                    .iter()
                    .find(|(p, _)| p == name)
                    .map_or(0, |(_, ns)| *ns)
            };
            vec![
                format!(
                    "{}{}",
                    unit_name(u),
                    if u.errors { " (errors)" } else { "" }
                ),
                duration(u.wall_ns),
                percent(u.attributed_ns, b.wall_ns),
                percent(phase("frontend"), u.wall_ns),
                bytes(u.peak_rss_bytes),
            ]
        })
        .collect();
    table(
        out,
        &["unit", "wall", "share*", "front end", "peak RSS"],
        &[false, true, true, true, true],
        &rows,
    );
    let _ = writeln!(
        out,
        "  * share of the build's wall time: each instant divided among the compilers running then"
    );
}

fn phases_section(out: &mut String, summary: &Summary) {
    let b = &summary.build;
    let _ = writeln!(out, "\nCompile time by phase (all units)");
    let rows: Vec<Vec<String>> = summary
        .phases
        .iter()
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
        out,
        &["phase", "share", "time", ""],
        &[false, true, true, false],
        &rows,
    );
}

fn timevars_section(out: &mut String, summary: &Summary, top: usize) {
    let b = &summary.build;
    if summary.timevar_units == 0 {
        let _ = writeln!(
            out,
            "\nGCC timevars: not collected (by default only with GCC 15 and later; see --timevars)"
        );
        return;
    }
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
        out,
        &["timevar", "share", "time"],
        &[false, true, true],
        &rows,
    );
}

fn passes_section(out: &mut String, summary: &Summary, top: usize) {
    let b = &summary.build;
    let _ = writeln!(out, "\nOptimization passes (self time, all units)");
    let rows: Vec<Vec<String>> = summary
        .passes
        .iter()
        .take(top)
        .map(|p| {
            vec![
                p.name.clone(),
                percent(p.self_ns, b.compiler_wall_ns),
                duration(p.self_ns),
                p.units.to_string(),
            ]
        })
        .collect();
    table(
        out,
        &["pass", "share", "time", "units"],
        &[false, true, true, true],
        &rows,
    );
}

fn functions_section(out: &mut String, summary: &Summary, top: usize) {
    let _ = writeln!(out, "\nFunctions (optimization pass time, all units)");
    let rows: Vec<Vec<String>> = summary
        .functions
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
        out,
        &["function", "time", "units", "defined at"],
        &[false, true, true, false],
        &rows,
    );
}

fn repeated_section(out: &mut String, summary: &Summary, top: usize) {
    let mut groups: Vec<_> = summary
        .functions
        .groups
        .iter()
        .filter(|g| g.repeated_ns > 0)
        .collect();
    if groups.is_empty() {
        return;
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.repeated_ns));
    let _ = writeln!(
        out,
        "\nOptimized in several units (repeated* optimization time)"
    );
    let rows: Vec<Vec<String>> = groups
        .iter()
        .take(top)
        .map(|g| {
            vec![
                abbreviate_templates(&g.name, MAX_NAME),
                duration(g.repeated_ns),
                g.units.to_string(),
                g.instances.to_string(),
                short_location(&g.file).to_owned(),
            ]
        })
        .collect();
    table(
        out,
        &[
            "function or template",
            "repeated*",
            "units",
            "instances",
            "defined in",
        ],
        &[false, true, true, true, false],
        &rows,
    );
    let _ = writeln!(
        out,
        "  * total minus the time of optimizing each function once"
    );
}

fn templates_section(out: &mut String, summary: &Summary, top: usize) {
    let b = &summary.build;
    let _ = writeln!(
        out,
        "\nTemplates (optimization pass time of their instances, all units)"
    );
    let rows: Vec<Vec<String>> = summary
        .functions
        .groups
        .iter()
        .filter(|g| g.is_template)
        .take(top)
        .map(|g| {
            vec![
                abbreviate_templates(&g.name, MAX_NAME),
                duration(g.passes_ns),
                percent(g.impact_ns, b.wall_ns),
                g.units.to_string(),
                g.instances.to_string(),
                short_location(&g.file).to_owned(),
            ]
        })
        .collect();
    table(
        out,
        &[
            "template",
            "time",
            "share*",
            "units",
            "instances",
            "defined in",
        ],
        &[false, true, true, true, true, false],
        &rows,
    );
    let _ = writeln!(
        out,
        "  * share of the build's wall time, weighting each unit's time by its share"
    );
}

fn headers_section(out: &mut String, summary: &Summary, costs: &[Measurement], top: usize) {
    let _ = writeln!(
        out,
        "\nHeaders included by the project (preprocessing time, all units)"
    );
    let cost = |path: &str| costs.iter().find(|m| m.header == path);
    let rows: Vec<Vec<String>> = summary
        .causes
        .includes
        .iter()
        .filter(|h| h.included_by_project)
        .take(top)
        .map(|h| {
            let alone = match cost(&h.path) {
                Some(Measurement {
                    standalone_ns: Some(ns),
                    ..
                }) => duration(*ns),
                Some(_) => "n/a".to_owned(),
                None => String::new(),
            };
            vec![
                h.path.clone(),
                h.units_including.to_string(),
                duration(h.preprocess_ns),
                alone,
                h.bytes.map(bytes_short).unwrap_or_default(),
            ]
        })
        .collect();
    table(
        out,
        &["header", "units", "preprocessing", "alone*", "size"],
        &[false, true, true, true, true],
        &rows,
    );
    let _ = writeln!(
        out,
        "  * compile time of the header on its own, measured by `gnumonic headers`{}",
        if costs.is_empty() { " (not run)" } else { "" }
    );
}

fn notes(out: &mut String, summary: &Summary) {
    if summary.build.compiler_runs == 0 {
        let _ = writeln!(
            out,
            "\nNo compiler runs were recorded: the build may have had nothing to compile, may use \
             a GCC that gnumonic did not find (--compiler PATH), or may not pass the environment \
             on to the compiler."
        );
    }
    if summary.ccache {
        let _ = writeln!(
            out,
            "\nccache is in use: units served from its cache were not compiled and are not \
             included (CCACHE_DISABLE=1 compiles every unit)"
        );
    }
    for u in &summary.unmeasured_compilers {
        let _ = writeln!(
            out,
            "\nNot measured: GCC {} ({}): {}",
            u.version, u.target, u.reason
        );
    }
    if !summary.unreadable_records.is_empty() {
        let _ = writeln!(
            out,
            "\n{} record(s) could not be read (compiler crashed or was killed?)",
            summary.unreadable_records.len()
        );
    }
}

// ---------------------------------------------------------------------------
// Formatting

fn unit_name(u: &UnitStats) -> String {
    match &u.variant {
        Some(variant) => format!("{} [{variant}]", u.source),
        None => u.source.clone(),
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

/// Label/value rows without a header.
fn plain_rows(out: &mut String, rows: &[Vec<String>]) {
    let width = rows.iter().map(|r| r[0].chars().count()).max().unwrap_or(0);
    for r in rows {
        let _ = writeln!(out, "  {:<width$}  {}", r[0], r[1]);
    }
}

fn table(out: &mut String, header: &[&str], right: &[bool], rows: &[Vec<String>]) {
    const MAX_FIRST: usize = 56;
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

fn bytes_short(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MiB", n as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KiB", n.div_ceil(1024))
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
