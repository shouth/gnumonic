// SPDX-License-Identifier: Apache-2.0
//
// The per-compiler-process record written by the gnumonic plugin
// (schema "gnumonic.invocation/1"), and normalization of GCC's timevar report.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "gnumonic.invocation/1";

#[derive(Debug, Clone, Deserialize)]
pub struct Invocation {
    pub schema: String,
    pub gcc: GccInfo,
    pub process: ProcessInfo,
    pub unit: UnitInfo,
    pub time: TimeInfo,
    pub memory: MemoryInfo,
    #[serde(default)]
    pub gc: GcStats,
    /// The plugin's own time; empty in records without it.
    #[serde(default)]
    pub own: Own,
    #[serde(default)]
    pub phase_marks: PhaseMarks,
    pub timevars: Option<RawTimevars>,
    pub passes: Vec<PassStat>,
    /// Every function that was parsed or optimized.
    #[serde(default)]
    pub functions: FunctionTable,
    /// Include tree; absent for non-C-family compilers (e.g. lto1).
    #[serde(default)]
    pub includes: Option<Includes>,
    pub status: Status,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct GccInfo {
    pub version: String,
    pub datestamp: Option<String>,
    pub devphase: Option<String>,
    pub revision: Option<String>,
    /// Compiler proper, e.g. "cc1plus".
    pub frontend: Option<String>,
    /// Language hook name, e.g. "GNU C++17".
    pub language: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProcessInfo {
    pub pid: i64,
    pub ppid: i64,
    pub cwd: String,
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct UnitInfo {
    pub main_input: Option<String>,
    pub dump_base: Option<String>,
    pub dump_dir: Option<String>,
    pub asm_output: Option<String>,
}

/// Times from CLOCK_MONOTONIC, comparable across processes on one machine.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct TimeInfo {
    /// When the plugin was initialised (shortly after the process started).
    pub start_ns: u64,
    /// When GCC finished (PLUGIN_FINISH).
    pub end_ns: u64,
    pub user_ns: u64,
    pub sys_ns: u64,
}

impl TimeInfo {
    pub fn wall_ns(&self) -> u64 {
        self.end_ns.saturating_sub(self.start_ns)
    }
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct MemoryInfo {
    /// Peak resident set size of the compiler process (getrusage ru_maxrss).
    pub peak_rss_bytes: u64,
}

/// Garbage collections of GCC's GC heap. Their time is excluded from pass
/// and function times.
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
pub struct GcStats {
    pub count: u64,
    pub wall_ns: u64,
    /// Every collection: (start, duration); empty in records without it.
    #[serde(default)]
    pub events: Vec<(u64, u64)>,
}

/// Timestamps (CLOCK_MONOTONIC) of compilation milestones, absent when not
/// reached (e.g. no optimization passes run with -fsyntax-only).
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
pub struct PhaseMarks {
    /// PLUGIN_START_UNIT: set-up done, parsing begins.
    pub start_unit: Option<u64>,
    /// First optimization pass executed (lowering of the first function).
    pub first_pass: Option<u64>,
    /// PLUGIN_ALL_IPA_PASSES_START.
    pub ipa_start: Option<u64>,
    /// Last PLUGIN_ALL_IPA_PASSES_END.
    pub ipa_end: Option<u64>,
    /// First PLUGIN_ALL_PASSES_START (per-function pipeline of the first
    /// function).
    pub first_all_passes: Option<u64>,
    /// Last PLUGIN_ALL_PASSES_END.
    pub last_all_passes_end: Option<u64>,
    /// PLUGIN_FINISH_UNIT: assembly output finished.
    pub finish_unit: Option<u64>,
}

/// A coarse compilation phase derived from [`PhaseMarks`]. Available for every
/// GCC version and nearly free, unlike timevars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Phase {
    /// Start of the compiler process to the start of parsing.
    Setup,
    /// Parsing, template instantiation and other front-end work.
    Frontend,
    /// Gimplification and lowering passes.
    Lowering,
    /// Early optimizations and interprocedural analysis.
    Ipa,
    /// Late interprocedural passes.
    LateIpa,
    /// Per-function optimization and RTL code generation.
    OptimizeCodegen,
    /// Writing the remaining assembly and debug information.
    Output,
    /// After the unit is finished.
    Finish,
}

impl Phase {
    pub const ALL: [Phase; 8] = [
        Phase::Setup,
        Phase::Frontend,
        Phase::Lowering,
        Phase::Ipa,
        Phase::LateIpa,
        Phase::OptimizeCodegen,
        Phase::Output,
        Phase::Finish,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Phase::Setup => "setup",
            Phase::Frontend => "frontend",
            Phase::Lowering => "lowering",
            Phase::Ipa => "ipa",
            Phase::LateIpa => "late_ipa",
            Phase::OptimizeCodegen => "optimize_codegen",
            Phase::Output => "output",
            Phase::Finish => "finish",
        }
    }
}

/// GCC's timevar report as emitted by the plugin: GCC's own JSON (GCC 14+) or
/// the text of -ftime-report (earlier versions).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "format", content = "data")]
pub enum RawTimevars {
    #[serde(rename = "gcc-json")]
    Json(serde_json::Value),
    #[serde(rename = "gcc-text")]
    Text(String),
    /// Already normalized (records loaded from a packed session store).
    #[serde(skip)]
    Normalized(Vec<Timevar>),
}

/// One pass instance (a pass name can occur at several places in GCC's
/// pipeline); older records have one entry per name instead.
#[derive(Debug, Clone, Deserialize)]
pub struct PassStat {
    pub name: String,
    /// "gimple", "rtl", "simple_ipa" or "ipa".
    #[serde(rename = "type")]
    pub kind: String,
    /// Top-level pass list: "lowering", "small_ipa", "regular_ipa",
    /// "late_ipa", "rest" or "other".
    pub list: String,
    /// Index of the enclosing pass instance in the record's passes, -1 at
    /// the top of a list (or when not recorded).
    #[serde(default = "no_parent")]
    pub parent: i64,
    /// GCC's static_pass_number of the instance (0 when not recorded).
    #[serde(default)]
    pub instance: i64,
    pub count: u64,
    pub inclusive_ns: u64,
    pub self_ns: u64,
    /// Garbage collection while this was the innermost pass (excluded from
    /// its self time); 0 when not recorded.
    #[serde(default)]
    pub gc_ns: u64,
}

fn no_parent() -> i64 {
    -1
}

/// A function as the plugin writes it: [name, assembler name, file index or
/// -1, line, passes_ns, flags (1 comdat, 2 public, 4 declared inline)].
/// Records written before function bodies were measured have another number
/// before the flags, the time of some functions' parsing; it is not read.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionRow {
    pub name: String,
    pub asm_name: Option<String>,
    pub file: i64,
    pub line: i64,
    pub passes_ns: u64,
    pub flags: u8,
}

impl<'de> Deserialize<'de> for FunctionRow {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{Error, SeqAccess, Visitor};
        struct Row;
        impl<'de> Visitor<'de> for Row {
            type Value = FunctionRow;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a function row")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<FunctionRow, A::Error> {
                fn next<'de, T: Deserialize<'de>, A: SeqAccess<'de>>(
                    seq: &mut A,
                ) -> Result<T, A::Error> {
                    seq.next_element()?
                        .ok_or_else(|| A::Error::custom("function row too short"))
                }
                let name = next(&mut seq)?;
                let asm_name = next(&mut seq)?;
                let file = next(&mut seq)?;
                let line = next(&mut seq)?;
                let passes_ns = next(&mut seq)?;
                let mut flags: u64 = next(&mut seq)?;
                if let Some(last) = seq.next_element()? {
                    flags = last;
                }
                Ok(FunctionRow {
                    name,
                    asm_name,
                    file,
                    line,
                    passes_ns,
                    flags: flags as u8,
                })
            }
        }
        d.deserialize_seq(Row)
    }
}

/// What a function body the front end processed is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BodyKind {
    /// A template's instance.
    Instance,
    /// A template's definition.
    Template,
    /// A function defined outside of a class.
    Source,
    /// Functions defined in a class, lambdas, implicit members.
    Other,
}

impl BodyKind {
    pub fn name(self) -> &'static str {
        match self {
            BodyKind::Instance => "instance",
            BodyKind::Template => "template",
            BodyKind::Source => "source",
            BodyKind::Other => "other",
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            0 => BodyKind::Instance,
            1 => BodyKind::Template,
            2 => BodyKind::Source,
            _ => BodyKind::Other,
        }
    }
}

/// [kind (0 instance, 1 template, 2 source, 3 other), 1 for a clone,
/// inclusive ns, self ns]
pub type BodyRow = (u8, u8, u64, u64);

/// The front end's time in a function's body, with what it does while in it
/// (like instantiating classes the body needs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Body {
    pub kind: BodyKind,
    /// A constructor or destructor variant made from another one.
    pub clone: bool,
    /// With the bodies processed while this one was; they overlap, so
    /// inclusive times do not add up.
    pub inclusive_ns: u64,
    /// Without those bodies and garbage collection.
    pub self_ns: u64,
}

/// Functions as written by the plugin: file paths once, then one row per
/// function.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FunctionTable {
    pub list: Vec<FunctionRow>,
    pub files: Vec<String>,
    /// Parallel to `list`: (index into the record's passes, self ns) for
    /// every pass run on the function. Empty in records without it.
    #[serde(default)]
    pub passes: Vec<Vec<(usize, u64)>>,
    /// Parallel to `list`: the front end's time in the function's body.
    /// Empty in records without it.
    #[serde(default)]
    pub bodies: Vec<Option<BodyRow>>,
}

/// One function of a unit.
#[derive(Debug, Clone)]
pub struct Function<'a> {
    pub name: &'a str,
    /// Mangled name, when GCC had assigned it.
    pub asm_name: Option<&'a str>,
    /// Defining file as the compiler saw it (for template instances, the
    /// template's file).
    pub file: Option<&'a str>,
    pub line: i64,
    /// Self time of the optimization passes run on it.
    pub passes_ns: u64,
    /// The same by pass: (index into the record's passes, self ns); empty
    /// when not recorded.
    pub pass_times: &'a [(usize, u64)],
    /// The front end's time in its body; None when the front end did not
    /// process one (an IPA clone, say) or it was not recorded.
    pub body: Option<Body>,
    /// Linkage flags describe the function in the source; for an IPA clone
    /// (".isra", ".constprop", ...), the function it was cloned from.
    ///
    /// Vague linkage (inline functions, template instances): every unit
    /// using it compiles its own copy and the linker keeps one.
    pub comdat: bool,
    pub public: bool,
    pub declared_inline: bool,
}

impl FunctionTable {
    pub fn iter(&self) -> impl Iterator<Item = Function<'_>> {
        self.list.iter().enumerate().map(|(i, f)| Function {
            name: &f.name,
            asm_name: f.asm_name.as_deref(),
            file: usize::try_from(f.file)
                .ok()
                .and_then(|i| self.files.get(i))
                .map(String::as_str),
            line: f.line,
            passes_ns: f.passes_ns,
            pass_times: self.passes.get(i).map_or(&[], Vec::as_slice),
            body: self.bodies.get(i).copied().flatten().map(
                |(kind, clone, inclusive_ns, self_ns)| Body {
                    kind: BodyKind::from_code(kind),
                    clone: clone != 0,
                    inclusive_ns,
                    self_ns,
                },
            ),
            comdat: f.flags & 1 != 0,
            public: f.flags & 2 != 0,
            declared_inline: f.flags & 4 != 0,
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Includes {
    pub files: Vec<IncludedFile>,
    /// (file index, parent node index or -1 for the main file, inclusive
    /// preprocessing ns). In C++ this is preprocessing and lexing only.
    pub nodes: Vec<(usize, i64, u64)>,
    /// Every #include directive, also those that read nothing (a file
    /// already read under an include guard or #pragma once); empty in
    /// records without them.
    #[serde(default)]
    pub directives: Vec<IncludeDirective>,
    /// Parallel to `directives`: the file each names, as GCC finds it (index
    /// into `files`, -1 if not known). Empty in records without it.
    #[serde(default)]
    pub directive_files: Vec<i64>,
}

impl Includes {
    /// For each node, whether it is inside another node of the same file (an
    /// include of the file while it is being read): its time is part of that
    /// node's and must not be added to it. `paths` names `files`.
    pub fn inside_itself(&self, paths: &[String]) -> Vec<bool> {
        self.nodes
            .iter()
            .map(|&(file, parent, _)| {
                let path = paths.get(file);
                let mut at = parent;
                while let Some(&(f, p, _)) =
                    usize::try_from(at).ok().and_then(|i| self.nodes.get(i))
                {
                    if paths.get(f) == path {
                        return true;
                    }
                    at = p;
                }
                false
            })
            .collect()
    }
}

/// (includer node or -1 for the main file, directive ("include",
/// "include_next" or "import"), name as written, 1 for <...>, line, node
/// entered or -1 when it read nothing).
pub type IncludeDirective = (i64, String, String, u8, i64, i64);

/// The plugin's own time. It is in no pass's, function body's or include's
/// time, but in the phases'. Only what it does itself, not its side effects.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Own {
    /// By phase (as Phase::ALL).
    pub phases: Vec<u64>,
    /// (what for, times, ns)
    pub hooks: Vec<(String, u64, u64)>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IncludedFile {
    pub path: String,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct Status {
    pub errors: bool,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct Diagnostics {
    pub markers_without_pass: u64,
    pub stale_pass_frames: u64,
    /// Function bodies whose end was seen without a start.
    #[serde(default)]
    pub bodies_unmatched: u64,
    /// Function bodies given up because an enclosing one ended first, and
    /// their time, which no other body has.
    #[serde(default)]
    pub bodies_dropped: u64,
    #[serde(default)]
    pub bodies_dropped_ns: u64,
    /// Function bodies still open at the end.
    #[serde(default)]
    pub bodies_open: u64,
    pub timer_owned: bool,
    pub finish_ns: u64,
}

/// One timevar, normalized across GCC versions. Values below GCC's reporting
/// threshold (about 5 ms) are omitted by GCC itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Timevar {
    pub name: String,
    pub wall_ns: u64,
    /// Bytes allocated in the GC heap while this timevar was active (not live
    /// memory: freed allocations are included).
    pub ggc_bytes: u64,
    pub children: Vec<Timevar>,
}

impl Invocation {
    /// The passes summed by name: one entry per pass name, in the order
    /// first seen, with counts and times added over its instances.
    pub fn passes_by_name(&self) -> Vec<PassStat> {
        let mut out: Vec<PassStat> = Vec::new();
        let mut index: HashMap<&str, usize> = HashMap::new();
        for p in &self.passes {
            match index.get(p.name.as_str()) {
                Some(&i) => {
                    let e = &mut out[i];
                    e.count += p.count;
                    e.inclusive_ns += p.inclusive_ns;
                    e.self_ns += p.self_ns;
                    e.gc_ns += p.gc_ns;
                }
                None => {
                    index.insert(&p.name, out.len());
                    out.push(PassStat {
                        parent: -1,
                        instance: 0,
                        ..p.clone()
                    });
                }
            }
        }
        out
    }

    pub fn from_slice(data: &[u8]) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_slice(data)?;
        match value.get("schema").and_then(|s| s.as_str()) {
            Some(SCHEMA) => {}
            Some(other) => bail!("unsupported schema {other:?} (expected {SCHEMA:?})"),
            None => bail!("not a gnumonic invocation record"),
        }
        Ok(serde_json::from_value(value)?)
    }

    /// Read a record, plain (`.json`, as the plugin writes it) or compressed
    /// (`.json.gz`, after the CLI packed the session).
    pub fn read(path: &Path) -> Result<Self> {
        let mut data =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        if path.extension().is_some_and(|e| e == "gz") {
            use std::io::Read;
            let mut plain = Vec::new();
            flate2::read::GzDecoder::new(data.as_slice())
                .read_to_end(&mut plain)
                .with_context(|| format!("cannot decompress {}", path.display()))?;
            data = plain;
        }
        Self::from_slice(&data).with_context(|| format!("invalid record {}", path.display()))
    }

    /// Wall time per coarse phase; the durations add up to the process's
    /// measured wall time. A milestone that was not reached is taken to
    /// coincide with the next one that was, so its phase has zero length and
    /// the time goes to the phase before it.
    pub fn phases(&self) -> Vec<(Phase, u64)> {
        let bounds = self.phase_bounds();
        Phase::ALL
            .iter()
            .enumerate()
            .map(|(i, &phase)| (phase, bounds[i + 1] - bounds[i]))
            .collect()
    }

    /// Garbage collection time by phase, from when each collection started;
    /// zero everywhere for records without collections listed.
    pub fn gc_by_phase(&self) -> Vec<(Phase, u64)> {
        let bounds = self.phase_bounds();
        let mut out: Vec<(Phase, u64)> = Phase::ALL.iter().map(|&p| (p, 0)).collect();
        for &(start, ns) in &self.gc.events {
            let i = bounds[1..]
                .iter()
                .position(|&b| start < b)
                .unwrap_or(Phase::ALL.len() - 1)
                .min(Phase::ALL.len() - 1);
            out[i].1 += ns;
        }
        out
    }

    /// The plugin's own time by phase; zero everywhere for records without it.
    pub fn own_by_phase(&self) -> Vec<(Phase, u64)> {
        let ns = |i: usize| self.own.phases.get(i).copied().unwrap_or(0);
        Phase::ALL
            .iter()
            .enumerate()
            .map(|(i, &p)| (p, ns(i)))
            .collect()
    }

    /// Start of each phase, then the end of the last.
    fn phase_bounds(&self) -> [u64; 9] {
        let m = &self.phase_marks;
        let marks = [
            Some(self.time.start_ns),
            m.start_unit,
            m.first_pass,
            m.ipa_start,
            m.ipa_end,
            m.first_all_passes,
            m.last_all_passes_end,
            m.finish_unit,
            Some(self.time.end_ns),
        ];
        let mut bounds = [0u64; 9];
        let mut next = self.time.end_ns;
        for i in (0..marks.len()).rev() {
            if let Some(t) = marks[i] {
                next = t.min(next);
            }
            bounds[i] = next;
        }
        // Clamp to non-decreasing order in case of reordered milestones.
        for i in 1..bounds.len() {
            bounds[i] = bounds[i].max(bounds[i - 1]);
        }
        bounds
    }

    /// The timevar report, normalized. Empty when timevars were disabled.
    /// The "TOTAL" pseudo-timevar is included as reported by GCC.
    pub fn timevars(&self) -> Result<Vec<Timevar>> {
        match &self.timevars {
            None => Ok(Vec::new()),
            Some(RawTimevars::Json(value)) => parse_json_timevars(value),
            Some(RawTimevars::Text(text)) => Ok(parse_text_timevars(text)),
            Some(RawTimevars::Normalized(timevars)) => Ok(timevars.clone()),
        }
    }
}

fn parse_json_timevars(value: &serde_json::Value) -> Result<Vec<Timevar>> {
    #[derive(Deserialize)]
    struct Report {
        timevars: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        name: String,
        elapsed: Elapsed,
        #[serde(default)]
        children: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Elapsed {
        /// Seconds.
        wall: f64,
        ggc_mem: u64,
    }
    fn convert(entry: Entry) -> Timevar {
        Timevar {
            name: entry.name,
            wall_ns: (entry.elapsed.wall * 1e9).round() as u64,
            ggc_bytes: entry.elapsed.ggc_mem,
            children: entry.children.into_iter().map(convert).collect(),
        }
    }
    let report = Report::deserialize(value).context("unexpected GCC timevar JSON")?;
    Ok(report.timevars.into_iter().map(convert).collect())
}

/// Parse the -ftime-report table printed by GCC 13 and earlier:
///
/// ```text
///  phase parsing                      :   0.22 ( 42%)   0.40 ( 68%)   0.61 ( 55%)    41M ( 60%)
///  `- template instantiation          :   0.05 (  9%)   0.02 (  3%)   0.07 (  6%)  8168k ( 12%)
///  TOTAL                              :   0.53          0.59          1.10           69M
/// ```
///
/// The columns present depend on the host, but wall time is always the one
/// before the final GGC column. Precision is 10 ms.
fn parse_text_timevars(text: &str) -> Vec<Timevar> {
    let mut result: Vec<Timevar> = Vec::new();
    for line in text.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if !line.starts_with(' ') {
            continue;
        }
        let values: Vec<&str> = rest
            .split_whitespace()
            .filter(|t| *t != "(" && !t.contains('%'))
            .collect();
        let [.., wall, ggc] = values.as_slice() else {
            continue;
        };
        let (Ok(wall), Some(ggc)) = (wall.parse::<f64>(), parse_size_amount(ggc)) else {
            continue;
        };
        let name = name.trim();
        let (is_child, name) = match name.strip_prefix("`- ") {
            Some(child) => (true, child),
            None => (false, name),
        };
        let timevar = Timevar {
            name: name.to_owned(),
            wall_ns: (wall * 1e9).round() as u64,
            ggc_bytes: ggc,
            children: Vec::new(),
        };
        match result.last_mut() {
            Some(parent) if is_child => parent.children.push(timevar),
            _ => result.push(timevar),
        }
    }
    result
}

/// GCC's SIZE_AMOUNT: a number with an optional k/M/G suffix (powers of 1024).
fn parse_size_amount(token: &str) -> Option<u64> {
    let (digits, scale) = match token.as_bytes().last()? {
        b'k' => (&token[..token.len() - 1], 1u64 << 10),
        b'M' => (&token[..token.len() - 1], 1 << 20),
        b'G' => (&token[..token.len() - 1], 1 << 30),
        _ => (token, 1),
    };
    digits.parse::<u64>().ok().map(|n| n * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT_REPORT: &str = "
Time variable                                   usr           sys          wall           GGC
 phase setup                        :   0.00 (  0%)   0.00 (  0%)   0.01 (  1%)  1882k (  3%)
 phase parsing                      :   0.22 ( 42%)   0.40 ( 68%)   0.61 ( 55%)    41M ( 60%)
 |name lookup                       :   0.09 ( 17%)   0.09 ( 15%)   0.14 ( 13%)  2321k (  3%)
 `- template instantiation          :   0.02 (  4%)   0.01 (  2%)   0.03 (  3%)   512k (  1%)
 phase finalize                     :   0.00 (  0%)   0.01 (  2%)   0.00 (  0%)     0  (  0%)
 TOTAL                              :   0.53          0.59          1.10           69M
";

    #[test]
    fn text_timevars() {
        let tv = parse_text_timevars(TEXT_REPORT);
        let names: Vec<_> = tv.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "phase setup",
                "phase parsing",
                "|name lookup",
                "phase finalize",
                "TOTAL"
            ]
        );
        assert_eq!(tv[1].wall_ns, 610_000_000);
        assert_eq!(tv[1].ggc_bytes, 41 << 20);
        assert_eq!(tv[2].children.len(), 1);
        assert_eq!(tv[2].children[0].name, "template instantiation");
        assert_eq!(tv[2].children[0].ggc_bytes, 512 << 10);
        assert_eq!(tv[3].ggc_bytes, 0);
        assert_eq!(tv[4].wall_ns, 1_100_000_000);
    }

    #[test]
    fn json_timevars() {
        let value = serde_json::json!({
            "timevars": [
                {"name": "phase parsing", "elapsed": {"user": 0.24, "sys": 0.42, "wall": 0.64, "ggc_mem": 41564512},
                 "children": [{"name": "template instantiation", "elapsed": {"wall": 0.05, "ggc_mem": 1024}}]},
                {"name": "TOTAL", "elapsed": {"wall": 1.2, "ggc_mem": 70000000}}
            ],
            "CHECKING_P": false
        });
        let tv = parse_json_timevars(&value).unwrap();
        assert_eq!(tv.len(), 2);
        assert_eq!(tv[0].wall_ns, 640_000_000);
        assert_eq!(tv[0].children[0].name, "template instantiation");
        assert_eq!(tv[1].name, "TOTAL");
    }

    fn record_with_marks(start: u64, end: u64, marks: serde_json::Value) -> Invocation {
        let value = serde_json::json!({
            "schema": SCHEMA,
            "gcc": {"version": "16.2.0"},
            "process": {"pid": 1, "ppid": 0, "cwd": "/", "argv": []},
            "unit": {},
            "time": {"start_ns": start, "end_ns": end, "user_ns": 0, "sys_ns": 0},
            "memory": {"peak_rss_bytes": 0},
            "phase_marks": marks,
            "timevars": null,
            "passes": [],
            "functions": {"list": [], "files": []},
            "status": {"errors": false},
            "diagnostics": {"markers_without_pass": 0, "stale_pass_frames": 0, "timer_owned": false, "finish_ns": 0}
        });
        Invocation::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap()
    }

    #[test]
    fn reads_of_a_file_within_itself() {
        // main > a.h > b.h > a.h, then c.h > a.h on its own.
        let inc: Includes = serde_json::from_value(serde_json::json!({
            "files": [{"path": "a.h", "bytes": null}, {"path": "b.h", "bytes": null},
                      {"path": "c.h", "bytes": null}],
            "nodes": [[0, -1, 100], [1, 0, 20], [0, 1, 5], [2, -1, 9], [0, 3, 4]]
        }))
        .unwrap();
        let paths = ["a.h", "b.h", "c.h"].map(str::to_owned);
        assert_eq!(
            inc.inside_itself(&paths),
            [false, false, true, false, false]
        );
    }

    #[test]
    fn function_rows_with_and_without_the_old_parse_time() {
        let rows: Vec<FunctionRow> = serde_json::from_str(
            r#"[["f", "_Z1fv", 0, 3, 100, 2], ["f", "_Z1fv", 0, 3, 100, 55, 2]]"#,
        )
        .unwrap();
        assert_eq!(rows[0], rows[1]);
        assert_eq!((rows[0].passes_ns, rows[0].flags), (100, 2));
    }

    #[test]
    fn phases_from_all_marks() {
        let rec = record_with_marks(
            100,
            200,
            serde_json::json!({"start_unit": 105, "first_pass": 140, "ipa_start": 150, "ipa_end": 160,
                               "first_all_passes": 165, "last_all_passes_end": 190, "finish_unit": 195}),
        );
        let phases: Vec<u64> = rec.phases().into_iter().map(|(_, ns)| ns).collect();
        assert_eq!(phases, [5, 35, 10, 10, 5, 25, 5, 5]);
    }

    #[test]
    fn phases_without_passes() {
        // -fsyntax-only: parsing runs until the unit is finished.
        let rec = record_with_marks(
            100,
            200,
            serde_json::json!({"start_unit": 110, "finish_unit": 190}),
        );
        let phases = rec.phases();
        assert_eq!(phases[0], (Phase::Setup, 10));
        assert_eq!(phases[1], (Phase::Frontend, 80));
        assert!(phases[2..7].iter().all(|(_, ns)| *ns == 0));
        assert_eq!(phases[7], (Phase::Finish, 10));
        assert_eq!(phases.iter().map(|(_, ns)| ns).sum::<u64>(), 100);
    }

    #[test]
    fn phases_without_marks() {
        let rec = record_with_marks(100, 200, serde_json::json!({}));
        let phases = rec.phases();
        assert_eq!(phases[0], (Phase::Setup, 100));
        assert_eq!(phases.iter().map(|(_, ns)| ns).sum::<u64>(), 100);
    }

    #[test]
    fn size_amounts() {
        assert_eq!(parse_size_amount("0"), Some(0));
        assert_eq!(parse_size_amount("1882k"), Some(1882 << 10));
        assert_eq!(parse_size_amount("41M"), Some(41 << 20));
        assert_eq!(parse_size_amount("x"), None);
    }

    #[test]
    fn rejects_other_schema() {
        let err = Invocation::from_slice(br#"{"schema": "something/2"}"#).unwrap_err();
        assert!(err.to_string().contains("unsupported schema"));
    }

    #[test]
    fn gc_goes_to_the_phase_it_started_in() {
        // start 100, start_unit 110, first_pass 140, ipa_start 150, ...
        let mut rec = record_with_marks(
            100,
            200,
            serde_json::json!({"start_unit": 110, "first_pass": 140, "ipa_start": 150, "ipa_end": 160,
                               "first_all_passes": 170, "last_all_passes_end": 180, "finish_unit": 190}),
        );
        rec.gc.events = vec![(105, 1), (120, 2), (139, 3), (155, 4), (175, 5)];
        let gc: Vec<(Phase, u64)> = rec.gc_by_phase();
        let of = |p: Phase| gc.iter().find(|e| e.0 == p).unwrap().1;
        assert_eq!(of(Phase::Setup), 1);
        assert_eq!(of(Phase::Frontend), 5);
        assert_eq!(of(Phase::Ipa), 4);
        assert_eq!(of(Phase::OptimizeCodegen), 5);
        assert_eq!(gc.iter().map(|e| e.1).sum::<u64>(), 15);
    }
}
