// SPDX-License-Identifier: Apache-2.0
//
// The per-compiler-process record written by the gnumonic plugin
// (schema "gnumonic.invocation/11"), and normalization of GCC's timevar report.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "gnumonic.invocation/11";

#[derive(Debug, Clone, Deserialize)]
pub struct Invocation {
    pub gcc: GccInfo,
    pub process: ProcessInfo,
    pub unit: UnitInfo,
    pub time: TimeInfo,
    pub memory: MemoryInfo,
    pub gc: GcStats,
    /// The plugin's own time.
    pub own: Own,
    pub phase_marks: PhaseMarks,
    pub timevars: Option<RawTimevars>,
    pub passes: Vec<PassStat>,
    /// Every function that was parsed or optimized.
    pub functions: FunctionTable,
    /// How templates came to be processed; absent but in C++.
    pub requests: Option<Requests>,
    /// Include tree; absent for non-C-family compilers (e.g. lto1).
    pub includes: Option<Includes>,
    pub status: Status,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Deserialize)]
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

#[derive(Debug, Clone, Deserialize)]
pub struct UnitInfo {
    pub main_input: Option<String>,
    pub dump_base: Option<String>,
    pub dump_dir: Option<String>,
    pub asm_output: Option<String>,
}

/// Times from CLOCK_MONOTONIC, comparable across processes on one machine.
#[derive(Debug, Clone, Deserialize)]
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

#[derive(Debug, Clone, Deserialize)]
pub struct MemoryInfo {
    /// Peak resident set size of the compiler process (getrusage ru_maxrss).
    pub peak_rss_bytes: u64,
}

/// Garbage collections of GCC's GC heap. Their time is excluded from pass
/// and function times.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct GcStats {
    pub count: u64,
    pub wall_ns: u64,
    /// Every collection: (start, duration).
    pub events: Vec<(u64, u64)>,
}

/// Timestamps (CLOCK_MONOTONIC) of compilation milestones, absent when not
/// reached (e.g. no optimization passes run with -fsyntax-only).
#[derive(Debug, Clone, Default, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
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

    pub fn description(self) -> &'static str {
        match self {
            Phase::Setup => "compiler start-up",
            Phase::Frontend => "preprocessing, parsing, template instantiation",
            Phase::Lowering => "gimplification and lowering",
            Phase::Ipa => "early optimizations, interprocedural analysis",
            Phase::LateIpa => "late interprocedural passes",
            Phase::OptimizeCodegen => "optimization and code generation per function",
            Phase::Output => "assembly and debug info output",
            Phase::Finish => "shutdown",
        }
    }

    /// Whether passes run in it.
    pub fn is_optimization(self) -> bool {
        matches!(
            self,
            Phase::Lowering | Phase::Ipa | Phase::LateIpa | Phase::OptimizeCodegen
        )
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
}

/// One pass instance (a pass name can occur at several places in GCC's
/// pipeline).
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
    /// the top of a list.
    pub parent: i64,
    /// GCC's static_pass_number of the instance.
    pub instance: i64,
    pub count: u64,
    pub inclusive_ns: u64,
    pub self_ns: u64,
    /// Garbage collection while this was the innermost pass (excluded from
    /// its self time).
    pub gc_ns: u64,
}

/// A function as the plugin writes it: [name, assembler name, file index or
/// -1, line, passes_ns, flags (1 comdat, 2 public, 4 declared inline)].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "(Name, Option<Name>, i64, i64, u64, u8)")]
pub struct FunctionRow {
    pub name: Name,
    pub asm_name: Option<Name>,
    pub file: i64,
    pub line: i64,
    pub passes_ns: u64,
    pub flags: u8,
}

impl From<(Name, Option<Name>, i64, i64, u64, u8)> for FunctionRow {
    fn from(row: (Name, Option<Name>, i64, i64, u64, u8)) -> Self {
        let (name, asm_name, file, line, passes_ns, flags) = row;
        FunctionRow {
            name,
            asm_name,
            file,
            line,
            passes_ns,
            flags,
        }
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
/// inclusive ns, self ns, the line it ends at or 0]
pub type BodyRow = (u8, u8, u64, u64, i64);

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
    /// The line it ends at (of a template's instance, its template's body), 0
    /// if not known; it begins at the function's line.
    pub end_line: i64,
}

/// Functions as written by the plugin: file paths once, then one row per
/// function.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FunctionTable {
    pub list: Vec<FunctionRow>,
    pub files: Vec<String>,
    /// Parallel to `list`, like `bodies`: (index into the record's passes, self ns) for
    /// every pass run on the function.
    pub passes: Ragged<(usize, u64)>,
    /// The front end's time in the function's body.
    pub bodies: Vec<Option<BodyRow>>,
    /// How the function's body came to be processed (a node of the record's
    /// requests), -1 when no template is involved.
    pub requests: Vec<i64>,
    /// What tells the function in the source apart, the same in all units,
    /// where known.
    pub identities: Vec<Option<u64>>,
    /// Written for tests (verify-identities): the mangled name of the same.
    #[serde(default)]
    pub mangled: Option<Vec<Option<String>>>,
    /// (instructions it was compiled to, copies of its body inlined into
    /// others, their instructions); None when all are 0.
    pub code: Vec<Option<(u64, u64, u64)>>,
    /// Of its instructions, those of each function inlined into it (the
    /// outermost one an instruction is of): (its index in `list`, copies,
    /// instructions).
    pub inlined: Ragged<(usize, u64, u64)>,
}

/// A string that many records have alike, like a function's or a template's
/// name: as records are read, those that are the same share one copy, as
/// the records of a session are all held while a report is written. It is a
/// `str` where one is wanted.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(std::sync::Arc<str>);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The one copy of `s` there is, or a new one.
    pub fn of(s: &str) -> Self {
        use std::collections::HashSet;
        use std::hash::{BuildHasher, RandomState};
        use std::sync::{Arc, LazyLock, Mutex};
        // In parts, each behind a lock of its own, as records are read in parallel.
        const PARTS: usize = 64;
        static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
        static PARTS_OF: LazyLock<Vec<Mutex<HashSet<Arc<str>>>>> =
            LazyLock::new(|| (0..PARTS).map(|_| Mutex::default()).collect());
        let part = &PARTS_OF[HASHER.hash_one(s) as usize % PARTS];
        let mut names = part.lock().unwrap();
        if let Some(name) = names.get(s) {
            return Name(Arc::clone(name));
        }
        let name: Arc<str> = Arc::from(s);
        names.insert(Arc::clone(&name));
        Name(name)
    }
}

impl std::ops::Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl Default for Name {
    fn default() -> Self {
        Name::of("")
    }
}

impl AsRef<Path> for Name {
    fn as_ref(&self) -> &Path {
        Path::new(&*self.0)
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl AsRef<str> for Name {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for Name {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Debug::fmt(&*self.0, f)
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for Name {
    fn from(s: &str) -> Self {
        Name::of(s)
    }
}

impl From<String> for Name {
    fn from(s: String) -> Self {
        Name::of(&s)
    }
}

impl<'de> Deserialize<'de> for Name {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Of;
        impl serde::de::Visitor<'_> for Of {
            type Value = Name;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a string")
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Name, E> {
                Ok(Name::of(s))
            }
        }
        d.deserialize_str(Of)
    }
}

/// Rows of items, as a list of lists is written, held as one: all the items
/// in one vector and where each row ends, so that a record's millions of
/// short rows (passes on each function) are not as many allocations. Row `i`
/// is `ragged[i]`.
#[derive(Debug, Clone)]
pub struct Ragged<T> {
    items: Vec<T>,
    ends: Vec<u32>,
}

impl<T> Default for Ragged<T> {
    fn default() -> Self {
        Ragged {
            items: Vec::new(),
            ends: Vec::new(),
        }
    }
}

impl<T> Ragged<T> {
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }
}

impl<T> std::ops::Index<usize> for Ragged<T> {
    type Output = [T];
    fn index(&self, row: usize) -> &[T] {
        let start = match row {
            0 => 0,
            _ => self.ends[row - 1] as usize,
        };
        &self.items[start..self.ends[row] as usize]
    }
}

impl<T> FromIterator<Vec<T>> for Ragged<T> {
    fn from_iter<I: IntoIterator<Item = Vec<T>>>(rows: I) -> Self {
        let mut ragged = Ragged::default();
        for row in rows {
            ragged.items.extend(row);
            ragged.ends.push(ragged.items.len() as u32);
        }
        ragged
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ragged<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{DeserializeSeed, SeqAccess, Visitor};
        use std::marker::PhantomData;

        /// Each row's items go straight into the one vector.
        struct Row<'a, T>(&'a mut Vec<T>);
        impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for Row<'_, T> {
            type Value = ();
            fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
                d.deserialize_seq(self)
            }
        }
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Row<'_, T> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(item) = seq.next_element()? {
                    self.0.push(item);
                }
                Ok(())
            }
        }

        struct Rows<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Rows<T> {
            type Value = Ragged<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of lists")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Ragged<T>, A::Error> {
                let mut ragged = Ragged::default();
                while seq.next_element_seed(Row(&mut ragged.items))?.is_some() {
                    let end = u32::try_from(ragged.items.len())
                        .map_err(|_| serde::de::Error::custom("more than 2^32 items in rows"))?;
                    ragged.ends.push(end);
                }
                ragged.items.shrink_to_fit();
                ragged.ends.shrink_to_fit();
                Ok(ragged)
            }
        }
        d.deserialize_seq(Rows(PhantomData))
    }
}

/// How templates came to be processed, as GCC tells it in errors ("required
/// from here"): trees of requests from places in the source, each of what the
/// one above needed. Only the first to need an instance is told.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Requests {
    pub items: Vec<RequestItem>,
    pub files: Vec<String>,
    /// (parent or -1, item, CPU ns of the samples taken there, how many those
    /// are, the same of those taken while no function body was being
    /// processed), parents first.
    pub nodes: Vec<(i64, usize, u64, u64, u64, u64)>,
    /// Templates of classes: (name, file, line).
    pub class_templates: Vec<(Name, Name, i64)>,
    /// All classes GCC instantiated in the unit, also those that no sample and
    /// no chain tells of: (class template, what the class is told by in all
    /// units, made from its template and arguments).
    pub classes: Vec<(usize, u64)>,
    /// Items that are variables GCC instantiated in the unit, all of them.
    pub instances: Vec<usize>,
    /// Samples taken, also while preprocessing.
    pub samples: u64,
    /// CPU time of the samples taken while preprocessing.
    pub lexing_ns: u64,
    /// CPU time of samples that were not kept.
    pub lost_ns: u64,
}

/// What requests are of: [kind, row in the functions or -1, name of what has no
/// row, file index or -1, line, the arguments of a template that is matched, the
/// identity of a class or 0].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "(u8, i64, Name, i64, i64, Name, u64)")]
pub struct RequestItem {
    pub kind: RequestKind,
    pub function: i64,
    pub name: Name,
    pub file: i64,
    pub line: i64,
    /// As far as they are known; "?" for one that is not.
    pub arguments: Name,
    /// Of a class that is a template's instance: as in Requests::classes.
    pub identity: u64,
}

impl From<(u8, i64, Name, i64, i64, Name, u64)> for RequestItem {
    fn from(row: (u8, i64, Name, i64, i64, Name, u64)) -> Self {
        let (kind, function, name, file, line, arguments, identity) = row;
        RequestItem {
            kind: RequestKind::from_code(kind),
            function,
            name,
            file,
            line,
            arguments,
            identity,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RequestKind {
    /// A function's body.
    Function,
    /// A class's definition.
    Class,
    /// Matching a template's arguments: overload resolution, partial
    /// specializations, aliases.
    Template,
    /// A variable or a member's initializer.
    Variable,
    /// A place in the source, where requests start.
    Place,
    /// Not a request: a file the front end is in, of samples.
    File,
}

impl RequestKind {
    pub fn name(self) -> &'static str {
        match self {
            RequestKind::Function => "function",
            RequestKind::Class => "class",
            RequestKind::Template => "template",
            RequestKind::Variable => "variable",
            RequestKind::Place => "place",
            RequestKind::File => "file",
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            0 => RequestKind::Function,
            1 => RequestKind::Class,
            2 => RequestKind::Template,
            3 => RequestKind::Variable,
            4 => RequestKind::Place,
            _ => RequestKind::File,
        }
    }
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
    /// The same by pass: (index into the record's passes, self ns).
    pub pass_times: &'a [(usize, u64)],
    /// The front end's time in its body; None when the front end did not
    /// process one (an IPA clone, say).
    pub body: Option<Body>,
    /// Linkage flags describe the function in the source; for an IPA clone
    /// (".isra", ".constprop", ...), the function it was cloned from.
    ///
    /// Vague linkage (inline functions, template instances): every unit
    /// using it compiles its own copy and the linker keeps one.
    pub comdat: bool,
    pub public: bool,
    pub declared_inline: bool,
    /// Of one with a body: whether every unit that uses it compiles it
    /// (inline, a template's instance, made by the compiler).
    pub everywhere: bool,
    /// What tells the function in the source apart, the same in all units:
    /// of a constructor's or destructor's variants, the one they are made
    /// from; of a clone, the function it is made from.
    pub identity: Option<u64>,
    /// What it was compiled to, and what inlining it left in others.
    pub code: Code,
    /// Of its instructions, those of each function inlined into it, the
    /// outermost one an instruction is of: (the function's index in the
    /// record, copies, instructions).
    pub inlined: &'a [(usize, u64, u64)],
}

/// What a function was compiled to in a unit: its instructions (but debug
/// ones), as GCC's last pass had them; and the copies of its body that
/// inlining left in other functions' instructions, with how many
/// instructions those are (with what was inlined into them).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Code {
    pub insns: u64,
    pub inlined_copies: u64,
    pub inlined_insns: u64,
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
            pass_times: &self.passes[i],
            body: self.bodies[i].map(|(kind, clone, inclusive_ns, self_ns, end_line)| Body {
                kind: BodyKind::from_code(kind),
                clone: clone != 0,
                inclusive_ns,
                self_ns,
                end_line,
            }),
            comdat: f.flags & 1 != 0,
            public: f.flags & 2 != 0,
            declared_inline: f.flags & 4 != 0,
            everywhere: f.flags & 8 != 0,
            identity: self.identities[i],
            code: self.code[i].map_or_else(
                Code::default,
                |(insns, inlined_copies, inlined_insns)| Code {
                    insns,
                    inlined_copies,
                    inlined_insns,
                },
            ),
            inlined: &self.inlined[i],
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Includes {
    pub files: Vec<IncludedFile>,
    /// The directories the preprocessor searched, in order, as far as it
    /// was seen to: (directory, 1 for a system directory).
    pub search_path: Vec<(String, u8)>,
    /// (file index, parent node index or -1 for the main file, inclusive
    /// preprocessing ns). In C++ this is preprocessing and lexing only.
    pub nodes: Vec<(usize, i64, u64)>,
    /// Every #include directive, also those that read nothing (a file
    /// already read under an include guard or #pragma once).
    pub directives: Vec<IncludeDirective>,
    /// Parallel to `directives`: the file each names, as GCC finds it (index
    /// into `files`, -1 if not known).
    pub directive_files: Vec<i64>,
}

/// (includer node or -1 for the main file, directive ("include",
/// "include_next" or "import"), name as written, 1 for <...>, line, node
/// entered or -1 when it read nothing).
pub type IncludeDirective = (i64, Name, Name, u8, i64, i64);

/// The plugin's own time. It is in no pass's, function body's or include's
/// time, but in the phases'. Only what it does itself, not its side effects.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Own {
    /// By phase (as Phase::ALL).
    pub phases: [u64; 8],
    /// (what for, times, ns)
    pub hooks: Vec<(String, u64, u64)>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IncludedFile {
    pub path: Name,
    pub bytes: Option<u64>,
    /// Where the preprocessor found it: the directory searched ("" of the
    /// main file), and whether that is a system directory.
    #[serde(default)]
    pub found_in: Option<Name>,
    #[serde(default)]
    pub system: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Status {
    pub errors: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Diagnostics {
    pub markers_without_pass: u64,
    pub stale_pass_frames: u64,
    /// Function bodies whose end was seen without a start.
    pub bodies_unmatched: u64,
    /// Function bodies given up because an enclosing one ended first, and
    /// their time, which no other body has.
    pub bodies_dropped: u64,
    pub bodies_dropped_ns: u64,
    /// Function bodies still open at the end.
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

impl Timevar {
    /// Those the reports list: without the total and the phases, which are
    /// told from the milestones.
    pub fn listed(timevars: Vec<Timevar>) -> Vec<Timevar> {
        let mut timevars = timevars;
        timevars.retain(|t| t.name != "TOTAL" && !t.name.starts_with("phase "));
        for t in &mut timevars {
            // GCC marks those that it counts in others with a bar.
            t.name = t.name.trim_start_matches('|').to_owned();
        }
        timevars
    }
}

impl Invocation {
    /// The self time of the passes by name, over the instances of each.
    pub fn passes_by_name(&self) -> HashMap<&str, u64> {
        let mut out: HashMap<&str, u64> = HashMap::new();
        for p in &self.passes {
            *out.entry(&p.name).or_default() += p.self_ns;
        }
        out
    }

    pub fn from_slice(data: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Schema {
            schema: Option<String>,
        }
        let schema: Schema = serde_json::from_slice(data)?;
        match schema.schema.as_deref() {
            Some(SCHEMA) => {}
            Some(other) => bail!("unsupported schema {other:?} (expected {SCHEMA:?})"),
            None => bail!("not a gnumonic invocation record"),
        }
        let mut record: Invocation = serde_json::from_slice(data)?;
        record.shrink();
        let f = &record.functions;
        let parallel = [
            f.passes.len(),
            f.bodies.len(),
            f.requests.len(),
            f.identities.len(),
        ] == [f.list.len(); 4];
        let named = record
            .includes
            .as_ref()
            .is_none_or(|i| i.directive_files.len() == i.directives.len());
        if !parallel || !named {
            bail!("columns of different lengths");
        }
        let nodes = record.requests.as_ref().map_or(&[][..], |r| &r.nodes);
        let items = record.requests.as_ref().map_or(0, |r| r.items.len());
        let ordered = nodes
            .iter()
            .enumerate()
            .all(|(i, n)| n.0 < i as i64 && n.1 < items);
        let instances = record.requests.iter().flat_map(|r| &r.instances);
        let ordered = ordered && instances.into_iter().all(|&i| i < items);
        let templates = record
            .requests
            .as_ref()
            .map_or(0, |r| r.class_templates.len());
        let mut classes = record.requests.iter().flat_map(|r| &r.classes);
        let ordered = ordered && classes.all(|&(of, _)| of < templates);
        if !ordered || f.requests.iter().any(|&n| n >= nodes.len() as i64) {
            bail!("requests that refer to nothing");
        }
        Ok(record)
    }

    /// Its large lists no larger than what they hold: a list read grows by
    /// doubling, and up to half of it is left empty. A session's records are
    /// all held while a report is written.
    fn shrink(&mut self) {
        let f = &mut self.functions;
        f.list.shrink_to_fit();
        f.bodies.shrink_to_fit();
        f.requests.shrink_to_fit();
        f.identities.shrink_to_fit();
        f.code.shrink_to_fit();
        self.passes.shrink_to_fit();
        if let Some(r) = &mut self.requests {
            r.items.shrink_to_fit();
            r.nodes.shrink_to_fit();
            r.classes.shrink_to_fit();
            r.class_templates.shrink_to_fit();
            r.instances.shrink_to_fit();
        }
        if let Some(i) = &mut self.includes {
            i.files.shrink_to_fit();
            i.nodes.shrink_to_fit();
            i.directives.shrink_to_fit();
            i.directive_files.shrink_to_fit();
        }
    }

    /// Read a record as the plugin writes it.
    pub fn read(path: &Path) -> Result<Self> {
        let data =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::from_slice(&data).with_context(|| format!("invalid record {}", path.display()))
    }

    /// Wall time per coarse phase; the durations add up to the process's
    /// measured wall time. A milestone that was not reached is taken to
    /// coincide with the next one that was, so its phase has zero length and
    /// the time goes to the phase before it.
    pub fn phases(&self) -> [(Phase, u64); 8] {
        let bounds = self.phase_bounds();
        std::array::from_fn(|i| (Phase::ALL[i], bounds[i + 1] - bounds[i]))
    }

    /// Garbage collection time by phase, from when each collection started.
    pub fn gc_by_phase(&self) -> [(Phase, u64); 8] {
        let bounds = self.phase_bounds();
        let mut out = Phase::ALL.map(|p| (p, 0));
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

    /// The plugin's own time by phase.
    pub fn own_by_phase(&self) -> [(Phase, u64); 8] {
        std::array::from_fn(|i| (Phase::ALL[i], self.own.phases[i]))
    }

    /// Start of each phase, then the end of the last.
    pub fn phase_bounds(&self) -> [u64; 9] {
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
            Some(RawTimevars::Text(text)) => parse_text_timevars(text),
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
fn parse_text_timevars(text: &str) -> Result<Vec<Timevar>> {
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
    if result.is_empty() && !text.trim().is_empty() {
        bail!("not a -ftime-report of a known format");
    }
    Ok(result)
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

/// A record of a unit that did nothing, with `fields` instead of its own.
#[cfg(test)]
pub(crate) fn test_value(fields: serde_json::Value) -> serde_json::Value {
    let mut value = serde_json::json!({
        "schema": SCHEMA,
        "gcc": {"version": "16.2.0", "frontend": "cc1plus"},
        "process": {"pid": 1, "ppid": 0, "cwd": "/", "argv": []},
        "unit": {},
        "time": {"start_ns": 0, "end_ns": 1, "user_ns": 0, "sys_ns": 0},
        "memory": {"peak_rss_bytes": 0},
        "gc": {"count": 0, "wall_ns": 0, "events": []},
        "own": {"phases": [0, 0, 0, 0, 0, 0, 0, 0], "hooks": []},
        "phase_marks": {},
        "timevars": null,
        "passes": [],
        "functions": {"list": [], "files": [], "passes": [], "bodies": [], "requests": [], "identities": [], "code": [], "inlined": []},
        "requests": null,
        "includes": null,
        "status": {"errors": false},
        "diagnostics": {"markers_without_pass": 0, "stale_pass_frames": 0, "bodies_unmatched": 0,
                        "bodies_dropped": 0, "bodies_dropped_ns": 0, "bodies_open": 0,
                        "timer_owned": false, "finish_ns": 0}
    });
    for (name, field) in fields.as_object().unwrap() {
        value[name] = field.clone();
    }
    value
}

#[cfg(test)]
pub(crate) fn test_record(fields: serde_json::Value) -> Invocation {
    Invocation::from_slice(&serde_json::to_vec(&test_value(fields)).unwrap()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_read_as_one_list() {
        let rows: Ragged<(usize, u64)> =
            serde_json::from_str("[[[0, 5], [2, 7]], [], [[1, 9]]]").unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(&rows[0], &[(0, 5), (2, 7)]);
        assert!(rows[1].is_empty());
        assert_eq!(&rows[2], &[(1, 9)]);
        let made: Ragged<u32> = vec![vec![1, 2], vec![], vec![3]].into_iter().collect();
        assert_eq!(
            (&made[0], &made[1], &made[2]),
            (&[1, 2][..], &[][..], &[3][..])
        );
    }

    #[test]
    fn names_alike_are_one_copy() {
        let names: Vec<Name> =
            serde_json::from_str(r#"["std::vector<int>", "f", "std::vector<int>"]"#).unwrap();
        assert_eq!(names[0], "std::vector<int>");
        assert!(std::ptr::eq(names[0].as_str(), names[2].as_str()));
        assert!(std::ptr::eq(names[1].as_str(), Name::of("f").as_str()));
    }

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
        assert!(parse_text_timevars("something else").is_err());
        let tv = parse_text_timevars(TEXT_REPORT).unwrap();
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
        test_record(serde_json::json!({
            "time": {"start_ns": start, "end_ns": end, "user_ns": 0, "sys_ns": 0},
            "phase_marks": marks,
        }))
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
        let gc = rec.gc_by_phase();
        let of = |p: Phase| gc.iter().find(|e| e.0 == p).unwrap().1;
        assert_eq!(of(Phase::Setup), 1);
        assert_eq!(of(Phase::Frontend), 5);
        assert_eq!(of(Phase::Ipa), 4);
        assert_eq!(of(Phase::OptimizeCodegen), 5);
        assert_eq!(gc.iter().map(|e| e.1).sum::<u64>(), 15);
    }
}
