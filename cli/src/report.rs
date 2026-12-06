// SPDX-License-Identifier: Apache-2.0
//
// Text reports of a session summary.
//
// The reports show measured data at two levels of detail and make no
// judgements: no thresholds pick what to show and no advice is given, since
// rules written for the projects we imagine would mislead on others. Rows are
// ordered by value, and every number says what was measured.
//
//   overview  `gnumonic report --brief`: the build as a whole, and the top
//             few units and functions or templates
//   details   `gnumonic report`: the same sections and more, N rows each;
//             nothing appears only in the overview

use std::fmt::Write;

use crate::invocation::Phase;
use crate::summary::{SessionExit, UnmeasuredCompiler};

/// A time of which a part is estimated from samples.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Time {
    pub ns: u64,
    pub estimated_ns: u64,
    pub samples: u64,
}

/// A function, as the text report lists it.
pub struct FunctionFact {
    pub name: String,
    /// Parsing its body, and its optimization: measured.
    pub own_ns: u64,
    pub units: u32,
    pub file: Option<String>,
}

/// A header, as the text report lists it.
pub struct HeaderFact {
    pub path: String,
    pub units: usize,
    /// Reading it alone, without what it includes.
    pub preprocess_ns: u64,
    /// Parsing it: its functions' bodies and what it declares, estimated so
    /// much of so many samples; not the instances its lines request. Then
    /// optimizing the functions defined in it, but instances.
    pub itself: Time,
    pub passes_ns: u64,
    pub bytes: Option<u64>,
}

/// A template, as the text report lists it.
pub struct TemplateFact {
    pub name: String,
    /// Parsing it with what it requests, without, and the samples
    /// that tell it.
    pub incl_ns: u64,
    pub self_ns: u64,
    pub samples: u64,
    /// Optimizing its instances that are functions: measured.
    pub passes_ns: u64,
    pub units: u32,
    pub instances: u32,
    pub file: Option<String>,
}

pub struct LeftOut {
    pub units: usize,
    /// Their wall times, summed.
    pub wall_ns: u64,
}

pub struct Health {
    /// Function bodies whose time could not be told (their start or end was
    /// not seen, or an enclosing one ended first), and the time of those
    /// given up, which no other body has.
    pub untimed_bodies: u64,
    pub untimed_ns: u64,
    /// Units where a pass was left open: gnumonic's marks of passes did not
    /// match GCC's.
    pub pass_mismatch_units: usize,
    /// gnumonic's own time in its callbacks in the units: measuring
    /// slows GCC down more than that (GCC's timers, sampling, being called
    /// after every pass), which is in the times told.
    pub overhead_ns: u64,
    /// Files of the project that changed while the build read them: they are
    /// not kept, and what is written on their lines is not shown.
    pub changed_files: Vec<String>,
}

pub struct BuildStats {
    /// Wall time of the whole build command.
    pub wall_ns: u64,
    pub cpus: usize,
    pub units: usize,
    pub failed_units: usize,
    /// Sum of compiler process wall times.
    pub compiler_wall_ns: u64,
    /// Sum of compiler process CPU (user + system) times.
    pub compiler_cpu_ns: u64,
    /// Time spent in GCC's garbage collector, summed over compiler processes.
    pub gc_ns: u64,
    /// Of GCC's frontend phase, reading files (the rest is parsing).
    pub preprocess_ns: u64,
    /// Time during which at least one compiler process was running.
    pub compiler_busy_ns: u64,
    /// Average number of compiler processes running while any was running.
    pub average_parallelism: f64,
    pub max_parallelism: usize,
    /// Largest peak RSS of a single compiler process.
    pub max_peak_rss_bytes: u64,
    /// Largest sum of the peak RSS of compiler processes running at the same
    /// time. An upper bound: their peaks need not coincide.
    pub max_concurrent_rss_bytes: u64,
}

pub struct UnitStats {
    /// Index of the unit's record in the session.
    pub index: usize,
    /// Main input, relative to the project root when possible.
    pub source: String,
    /// When the same source is compiled more than once (e.g. for several
    /// language standards), the arguments that distinguish this compile.
    pub variant: Option<String>,
    pub wall_ns: u64,
    /// Of GCC's frontend phase, reading files (the rest is parsing).
    pub preprocess_ns: u64,
    /// Estimated share of the build's wall time: the unit's running time with
    /// each instant divided among the compiler processes running then.
    pub attributed_ns: u64,
    pub peak_rss_bytes: u64,
    pub phases: [(Phase, u64); 8],
    pub errors: bool,
}

pub struct PassTotal {
    pub name: String,
    pub self_ns: u64,
    pub units: usize,
}

pub struct TimevarTotal {
    pub name: String,
    pub wall_ns: u64,
    /// What GCC allocated in its collected heap under it.
    pub ggc_bytes: u64,
}

pub struct Compiler {
    pub version: String,
    pub units: usize,
}

/// What a text report tells, as the database's views have it.
pub struct Data {
    pub scope: Option<crate::scope::Named>,
    pub exit: Option<SessionExit>,
    pub build: BuildStats,
    /// The slowest first.
    pub units: Vec<UnitStats>,
    pub phases: Vec<(Phase, u64)>,
    pub passes: Vec<PassTotal>,
    pub compilers: Vec<Compiler>,
    pub timevars: Vec<TimevarTotal>,
    pub timevar_units: usize,
    pub unread_timevars: usize,
    pub in_several_ns: u64,
    /// Of that, what one unit each would not take (repeated_functions).
    pub repeat_ns: u64,
    pub functions: Vec<FunctionFact>,
    pub templates: Vec<TemplateFact>,
    pub headers: Vec<HeaderFact>,
    pub unmeasured_compilers: Vec<UnmeasuredCompiler>,
    pub ccache: bool,
    pub precompiled: usize,
    pub others: LeftOut,
    pub checks: LeftOut,
    pub unreadable_records: usize,
    pub health: Health,
}

/// The overview.
pub fn render_overview(summary: &Data) -> String {
    let mut out = String::new();
    build_section(&mut out, summary);
    if summary.build.units == 0 {
        notes(&mut out, summary);
        return out;
    }
    units_section(&mut out, summary, 5);
    functions_section(&mut out, summary, 3);
    notes(&mut out, summary);
    out
}

/// Every section, `top` rows each.
pub fn render_details(summary: &Data, top: usize) -> String {
    let mut out = String::new();
    let top = top.max(1);
    build_section(&mut out, summary);
    if summary.build.units == 0 {
        notes(&mut out, summary);
        return out;
    }
    units_section(&mut out, summary, top);
    phases_section(&mut out, summary);
    timevars_section(&mut out, summary, top);
    passes_section(&mut out, summary, top);
    functions_section(&mut out, summary, top);
    templates_section(&mut out, summary, top);
    headers_section(&mut out, summary, top);
    notes(&mut out, summary);
    out
}

// ---------------------------------------------------------------------------
// Sections

fn build_section(out: &mut String, summary: &Data) {
    let b = &summary.build;
    let exit = match &summary.exit {
        Some(SessionExit::Code(0)) => "succeeded".to_owned(),
        Some(SessionExit::Code(code)) => format!("failed with exit code {code}"),
        Some(SessionExit::Signal(sig)) => format!("was killed by signal {sig}"),
        None => "did not finish".to_owned(),
    };
    if let Some(scope) = &summary.scope {
        let precompiled = match summary.precompiled {
            0 => String::new(),
            n => format!(", and {n} precompiled header{} used there", plural(n)),
        };
        let _ = writeln!(out, "Report of {scope}{precompiled}");
    }
    let all_units = b.units + summary.others.units;
    let _ = writeln!(
        out,
        "Build {exit} in {}: {}{} unit{}{}{} on {} CPU{}",
        duration(b.wall_ns),
        match summary.scope {
            Some(_) => format!("{} of ", b.units),
            None => String::new(),
        },
        all_units,
        plural(all_units),
        if b.failed_units > 0 {
            format!(" ({} with errors)", b.failed_units)
        } else {
            String::new()
        },
        match summary.compilers.as_slice() {
            [] => String::new(),
            [one] => format!(" with GCC {}", one.version),
            all => format!(
                " with {}",
                all.iter()
                    .map(|c| format!("GCC {} ({})", c.version, c.units))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        b.cpus,
        plural(b.cpus),
    );
    if b.units == 0 {
        let _ = writeln!(
            out,
            "  no units{}",
            if summary.checks.units > 0 {
                " but configure checks"
            } else {
                " were recorded"
            }
        );
        return;
    }

    // What several compilers do at once is told of all of them.
    let all = match summary.scope {
        Some(_) => ", all compilers",
        None => "",
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    rows.push(vec![
        "compilers running".into(),
        format!(
            "{} of the build, {:.1} at once on average (max {}){all}",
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
    let phases = |of: &dyn Fn(Phase) -> bool| -> u64 {
        let of = summary.phases.iter().filter(|(p, _)| of(*p));
        of.map(|(_, ns)| ns).sum()
    };
    let frontend = phases(&|p| p == Phase::Frontend);
    let parsing = frontend.saturating_sub(b.preprocess_ns);
    let backend = phases(&Phase::is_optimization);
    let other = b.compiler_wall_ns.saturating_sub(frontend + backend);
    rows.push(vec![
        "compile time".into(),
        format!(
            "{} in total ({} CPU): preprocessing {}, parsing {}, optimization {}, other {}",
            duration(b.compiler_wall_ns),
            duration(b.compiler_cpu_ns),
            percent(b.preprocess_ns, b.compiler_wall_ns),
            percent(parsing, b.compiler_wall_ns),
            percent(backend, b.compiler_wall_ns),
            percent(other, b.compiler_wall_ns)
        ),
    ]);
    let in_several = summary.in_several_ns;
    rows.push(vec![
        "in several units".into(),
        format!(
            "{} ({} of compile time) is in functions that several units process, {} more than one unit each would take",
            duration(in_several),
            percent(in_several, b.compiler_wall_ns),
            duration(summary.repeat_ns)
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
            "up to {} per compiler, up to {} at once (sum of concurrent peaks{all})",
            bytes(b.max_peak_rss_bytes),
            bytes(b.max_concurrent_rss_bytes)
        ),
    ]);
    plain_rows(out, &rows);
}

fn units_section(out: &mut String, summary: &Data, top: usize) {
    let b = &summary.build;
    let _ = writeln!(out, "\nSlowest units");
    let rows: Vec<Vec<String>> = summary
        .units
        .iter()
        .take(top)
        .map(|u| {
            let front_end = u.phases.iter().find(|(p, _)| *p == Phase::Frontend);
            let parsing = front_end
                .map_or(0, |(_, ns)| *ns)
                .saturating_sub(u.preprocess_ns);
            vec![
                format!(
                    "{}{}",
                    unit_name(u),
                    if u.errors { " (errors)" } else { "" }
                ),
                duration(u.wall_ns),
                percent(u.attributed_ns, b.wall_ns),
                percent(u.preprocess_ns, u.wall_ns),
                percent(parsing, u.wall_ns),
                bytes(u.peak_rss_bytes),
            ]
        })
        .collect();
    table(
        out,
        &[
            "unit",
            "wall",
            "share*",
            "preprocessing",
            "parsing",
            "peak RSS",
        ],
        &[false, true, true, true, true, true],
        &rows,
    );
    let _ = writeln!(
        out,
        "  * share of the build's wall time: each instant divided among the compilers running then"
    );
}

fn phases_section(out: &mut String, summary: &Data) {
    let b = &summary.build;
    let _ = writeln!(out, "\nCompile time by phase (all units)");
    let row = |name: &str, ns: u64, about: &str| {
        vec![
            name.to_owned(),
            percent(ns, b.compiler_wall_ns),
            duration(ns),
            about.to_owned(),
        ]
    };
    // GCC's frontend phase as reading files and parsing.
    let rows: Vec<Vec<String>> = summary
        .phases
        .iter()
        .flat_map(|&(phase, ns)| match phase {
            Phase::Frontend => vec![
                row(
                    "preprocessing",
                    b.preprocess_ns,
                    "reading files: preprocessing and lexing",
                ),
                row(
                    "parsing",
                    ns.saturating_sub(b.preprocess_ns),
                    "parsing, semantic analysis, template instantiation",
                ),
            ],
            _ => vec![row(phase.name(), ns, phase.description())],
        })
        .collect();
    table(
        out,
        &["phase", "share", "time", ""],
        &[false, true, true, false],
        &rows,
    );
}

fn timevars_section(out: &mut String, summary: &Data, top: usize) {
    let b = &summary.build;
    if summary.timevar_units == 0 && summary.unread_timevars > 0 {
        return;
    }
    if summary.timevar_units == 0 {
        let _ = writeln!(
            out,
            "\nGCC timevars: not collected (by default only with GCC 15 and later; see --timevars)"
        );
        return;
    }
    let _ = writeln!(
        out,
        "\nGCC timevars ({} of {} units; categories overlap; allocated: in GCC's collected heap, freed or not)",
        summary.timevar_units, b.units
    );
    let rows: Vec<Vec<String>> = summary
        .timevars
        .iter()
        .take(top)
        .map(|t| {
            vec![
                t.name.clone(),
                percent(t.wall_ns, b.compiler_wall_ns),
                duration(t.wall_ns),
                bytes(t.ggc_bytes),
            ]
        })
        .collect();
    table(
        out,
        &["timevar", "share", "time", "allocated"],
        &[false, true, true, true],
        &rows,
    );
}

fn passes_section(out: &mut String, summary: &Data, top: usize) {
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

fn functions_section(out: &mut String, facts: &Data, top: usize) {
    let _ = writeln!(out, "\nFunctions (parsing and optimization, all units)");
    let rows: Vec<Vec<String>> = facts
        .functions
        .iter()
        .take(top)
        .map(|f| {
            vec![
                abbreviate_templates(&f.name, MAX_NAME),
                duration(f.own_ns),
                f.units.to_string(),
                short_location(f.file.as_deref().unwrap_or("")).to_owned(),
            ]
        })
        .collect();
    table(
        out,
        &["function", "time", "units", "defined in"],
        &[false, true, true, false],
        &rows,
    );
    let _ = writeln!(
        out,
        "  parsing its body, and its optimization; measured, and rows do not overlap"
    );
}

fn templates_section(out: &mut String, facts: &Data, top: usize) {
    let _ = writeln!(
        out,
        "\nTemplates (parsing and optimization of their instances, all units)"
    );
    let rows: Vec<Vec<String>> = facts
        .templates
        .iter()
        .take(top)
        .map(|t| {
            // Of so many of its samples as its time is of the whole.
            let samples = t.samples * t.self_ns / t.incl_ns.max(1);
            vec![
                abbreviate_templates(&t.name, MAX_NAME),
                if t.self_ns > t.passes_ns {
                    estimate(t.self_ns + t.passes_ns, samples)
                } else {
                    duration(t.self_ns + t.passes_ns)
                },
                estimate(t.self_ns, samples),
                duration(t.passes_ns),
                t.units.to_string(),
                t.instances.to_string(),
                short_location(t.file.as_deref().unwrap_or("")).to_owned(),
            ]
        })
        .collect();
    table(
        out,
        &[
            "template",
            "time",
            "parsing",
            "optimization",
            "units",
            "instances",
            "defined in",
        ],
        &[false, true, true, true, true, true, false],
        &rows,
    );
    let _ = writeln!(
        out,
        "  processing its instances, without the instances they request, estimated from samples (\u{2248}),\n  \
         and optimizing those that are functions, measured; rows do not overlap"
    );
}

fn headers_section(out: &mut String, facts: &Data, top: usize) {
    let _ = writeln!(
        out,
        "\nHeaders included by the project (preprocessing, parsing and optimization, all units)"
    );
    let rows: Vec<Vec<String>> = facts
        .headers
        .iter()
        .take(top)
        .map(|h| {
            let all = Time {
                ns: h.preprocess_ns + h.itself.ns + h.passes_ns,
                ..h.itself
            };
            vec![
                h.path.clone(),
                time(all),
                duration(h.preprocess_ns),
                time(h.itself),
                duration(h.passes_ns),
                h.units.to_string(),
                h.bytes.map(bytes_short).unwrap_or_default(),
            ]
        })
        .collect();
    table(
        out,
        &[
            "header",
            "time",
            "preprocessing",
            "parsing",
            "optimization",
            "units",
            "size",
        ],
        &[false, true, true, true, true, true, true],
        &rows,
    );
    let _ = writeln!(
        out,
        "  the header itself, without what it includes: reading it, what it declares and its functions'\n  \
         bodies, partly estimated from samples (\u{2248}), and optimizing the functions defined in it; not the\n  \
         instances of templates its lines request, which are where they are requested first; rows do not overlap"
    );
}

/// A time, as an estimate when most of it is estimated.
fn time(t: Time) -> String {
    if t.estimated_ns * 2 > t.ns {
        estimate(t.ns, t.samples)
    } else {
        duration(t.ns)
    }
}

/// An estimated time: with no more digits than its samples tell.
pub fn estimate(ns: u64, samples: u64) -> String {
    let digits = match samples {
        2500.. => 3,
        100.. => 2,
        _ => 1,
    };
    let round = |x: f64| {
        if x <= 0.0 {
            return 0.0;
        }
        let scale = 10f64.powi(digits - 1 - x.log10().floor() as i32);
        (x * scale).round() / scale
    };
    let ms = round(ns as f64 / 1e6);
    if ms < 1.0 {
        return "\u{2248} < 1 ms".to_owned();
    }
    if ms < 1000.0 {
        return format!("\u{2248} {ms} ms");
    }
    let s = round(ns as f64 / 1e9);
    let decimals = (digits - 1 - s.log10().floor() as i32).max(0) as usize;
    format!("\u{2248} {s:.decimals$} s")
}

fn notes(out: &mut String, summary: &Data) {
    if summary.others.units > 0 {
        let _ = writeln!(
            out,
            "\nNot in this report: {} unit{}, {}",
            summary.others.units,
            plural(summary.others.units),
            duration(summary.others.wall_ns)
        );
    }
    let checks = &summary.checks;
    if checks.units > 0 {
        let _ = writeln!(
            out,
            "\nConfigure checks: {} run{}, {} (not included{})",
            checks.units,
            plural(checks.units),
            duration(checks.wall_ns),
            match summary.scope {
                // Their sources can be elsewhere.
                Some(_) => "",
                None => "; --configure-checks includes them",
            }
        );
    }
    if summary.build.units == 0 && checks.units == 0 {
        let _ = writeln!(
            out,
            "\nNo units were recorded: the build may have had nothing to compile, may use \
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
    if summary.unread_timevars > 0 {
        let _ = writeln!(
            out,
            "\nGCC timevars of {} unit{} could not be read: an unknown format",
            summary.unread_timevars,
            plural(summary.unread_timevars)
        );
    }
    let b = &summary.build;
    let h = &summary.health;
    if b.failed_units > 0 {
        let _ = writeln!(
            out,
            "\n{} unit{} ended with errors: GCC stopped, so what it measured stops there too",
            b.failed_units,
            plural(b.failed_units)
        );
    }
    if b.max_parallelism > b.cpus {
        let _ = writeln!(
            out,
            "\nUp to {} compilers ran at once on {} CPUs: their times include waiting for a CPU",
            b.max_parallelism, b.cpus
        );
    }
    if h.untimed_bodies > 0 {
        let _ = writeln!(
            out,
            "\n{} function bod{} could not be timed (their start or end was not seen){}",
            h.untimed_bodies,
            if h.untimed_bodies == 1 { "y" } else { "ies" },
            if h.untimed_ns > 0 {
                format!("; {} of time is in no body", duration(h.untimed_ns))
            } else {
                String::new()
            }
        );
    }
    if h.pass_mismatch_units > 0 {
        let _ = writeln!(
            out,
            "\nIn {} unit{} gnumonic's marks of passes did not match GCC's: some pass times may be off",
            h.pass_mismatch_units,
            plural(h.pass_mismatch_units)
        );
    }
    if h.overhead_ns * 10 > b.compiler_wall_ns {
        let _ = writeln!(
            out,
            "\ngnumonic's callbacks took {} of compiling the units ({}), more than usual: that is apart from \
             the times told, but measuring slows GCC down more than its callbacks take, and that is in them",
            duration(h.overhead_ns),
            percent(h.overhead_ns, b.compiler_wall_ns)
        );
    }
    if !h.changed_files.is_empty() {
        let shown: Vec<&str> = h.changed_files.iter().take(3).map(String::as_str).collect();
        let more = h.changed_files.len() - shown.len();
        let _ = writeln!(
            out,
            "\n{} file{} of the project changed while the build read them ({}{}): they are not kept, and what is written on their lines is not shown",
            h.changed_files.len(),
            plural(h.changed_files.len()),
            shown.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        );
    }
    if summary.unreadable_records > 0 {
        let _ = writeln!(
            out,
            "\n{} record(s) could not be read (compiler crashed or was killed?)",
            summary.unreadable_records
        );
    }
}

// ---------------------------------------------------------------------------
// Formatting

/// A unit by its source, and what tells it apart from other compiles of
/// the same source, cut so that the source stays in view.
fn unit_name(u: &UnitStats) -> String {
    match &u.variant {
        Some(variant) => format!("{} [{}]", u.source, truncate_back(variant, MAX_VARIANT)),
        None => u.source.clone(),
    }
}

const MAX_VARIANT: usize = 24;

/// Shorten from the back, keeping the start.
fn truncate_back(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let head: String = s.chars().take(max - 3).collect();
    format!("{head}...")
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

pub fn plural(n: usize) -> &'static str {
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

pub fn bytes_short(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MiB", n as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KiB", n.div_ceil(1024))
    }
}

pub fn percent(part: u64, whole: u64) -> String {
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
    fn estimates() {
        assert_eq!(estimate(1_234_567_890, 5000), "\u{2248} 1.23 s");
        assert_eq!(estimate(1_234_567_890, 50), "\u{2248} 1 s");
        assert_eq!(estimate(45_600_000, 200), "\u{2248} 46 ms");
        assert_eq!(estimate(300_000, 10), "\u{2248} < 1 ms");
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
