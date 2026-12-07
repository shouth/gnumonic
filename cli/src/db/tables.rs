// SPDX-License-Identifier: Apache-2.0
//
// The tables hold what was measured, one Parquet file each (db/<name>.parquet
// in the session).
//
// Conventions:
// - Times are in nanoseconds. *_ns is measured. *_est_ns is estimated from
//   samples of GCC's front end, scaled to its measured time, and comes with
//   the number of samples it is based on.
// - Points in time of a unit (start_ns, end_ns) count from the start of the
//   build. build.started_at is that start, in seconds since the Unix epoch.
// - In tables of measurements, a row's time is its own and excludes what is
//   below it, so times add up. Where a table has both, self_* excludes what
//   is below and incl_* includes it.
// - Trees have parent, depth and pre/post order columns, and a closure table
//   with each node and the nodes above it. Columns derived from the tree
//   alone (root_node, path_id, fold_node) encode the tree; they are not
//   measurements.
// - A unit is one run of a compiler proper (units.unit). Unit and node
//   numbers are local to a session. Ids of what is the same across the build
//   (file, function, template, instance, pass, compiler) are 64-bit hashes,
//   equal across sessions of the same build.
// - Paths are absolute and normalized, as the compilers saw them.

use super::table::{TableDoc, table};

table! {
    /// The build: one row.
    Build "build" {
        /// The command that was measured.
        command: Vec<String>,
        /// The directory it ran in.
        cwd: String,
        /// Its wall time: until it ended or, if its end was not seen, until the
        /// last compiler ended.
        wall_ns: i64,
        /// True when the end of the build was seen.
        finished: bool,
        /// When it started, in seconds since the Unix epoch. Points in time of
        /// units (start_ns, end_ns) count from here.
        started_at: i64,
        /// Its exit code; null if it was not seen or a signal ended it.
        exit_code: Option<i32>,
        /// The signal that ended it, if any.
        exit_signal: Option<i32>,
        /// The number of processors of the machine.
        cpus: i32,
        /// Time during which at least one unit was compiling. Covers all units,
        /// also those outside the scope.
        busy_ns: i64,
        /// The largest number of units compiling at once.
        max_parallelism: i32,
        /// The largest sum of the peak memory of units compiling at once. An
        /// upper bound: the peaks need not coincide.
        max_concurrent_rss_bytes: i64,
        /// The wall times of all units, summed.
        units_wall_ns: i64,
        /// True when ccache was part of the build.
        ccache: bool,
        /// How GCC's timevars were collected: auto, on or off (see `gnumonic
        /// --timevars`).
        timevar_mode: String,
        /// The directory that contains the sources of the build's units, when
        /// there is a meaningful one.
        sources_root: Option<String>,
        /// The version of gnumonic that made this database.
        gnumonic_version: String,
        /// The version of these tables (gnumonic.db/N).
        schema: String,
    }
}

table! {
    /// One row per version of GCC that ran in the build.
    Compilers "compilers" {
        /// The compiler.
        compiler: i64,
        /// GCC's version.
        version: String,
        /// GCC's revision, if it reports one.
        revision: Option<String>,
        /// The compiler proper, for example cc1plus.
        frontend: Option<String>,
    }
}

table! {
    /// Compilers in the build that gnumonic could not measure.
    UnmeasuredCompilers "unmeasured_compilers" {
        /// GCC's version.
        version: String,
        /// The target it compiles for.
        target: String,
        /// Why it could not be measured.
        reason: String,
    }
}

table! {
    /// Records of units that could not be read, for example because a crash cut
    /// them off.
    UnreadableRecords "unreadable_records" {
        /// The path of the record.
        path: String,
    }
}

table! {
    /// One row per translation unit: a single run of a compiler proper (cc1,
    /// cc1plus, lto1, ...). This includes runs that build a precompiled header
    /// and configure checks.
    Units "units" {
        /// The unit. Units are numbered in the order they started; the numbers
        /// differ between sessions.
        unit: i32,
        /// 'build', or 'check' for a configure check: what a build system
        /// compiles to probe the compiler and the system (CMake's try_compile).
        /// Checks are not part of the project.
        kind: String,
        /// The compiled source file (files.file); null if there is none.
        source: Option<i64>,
        /// The header whose precompiled form this unit builds (files.file), if
        /// any.
        pch_makes: Option<i64>,
        /// The directory the compiler ran in.
        cwd: String,
        /// The command line of the compiler proper.
        argv: Vec<String>,
        /// The options that describe the compilation, without per-file paths
        /// (outputs, dependency files). Paths are relative to
        /// build.sources_root.
        options: Vec<String>,
        /// For a source compiled more than once: what distinguishes this
        /// compilation (the options the others do not have, or else its
        /// object's directory). Null otherwise.
        variant: Option<String>,
        /// The directory where the build puts its output, absolute: the dump
        /// directory (-dumpdir) that GCC's driver derives from the object
        /// file's path. Build systems put the objects of one target in one
        /// directory (CMake: .../CMakeFiles/<target>.dir), so it tells targets
        /// apart. Null when the compiler was not given one (before GCC 11).
        output_dir: Option<String>,
        /// The compiler (compilers.compiler).
        compiler: i64,
        /// GCC's name of the language, for example "GNU C++17".
        language: Option<String>,
        /// The process id.
        pid: i64,
        /// The parent process id.
        ppid: i64,
        /// When it started, from the start of the build.
        start_ns: i64,
        /// When it ended, from the start of the build.
        end_ns: i64,
        /// User CPU time.
        user_ns: i64,
        /// System CPU time.
        sys_ns: i64,
        /// Peak resident memory.
        peak_rss_bytes: i64,
        /// True when the compilation ended with errors.
        errors: bool,
        /// Garbage collection of GCC's heap.
        gc_ns: i64,
        /// True when the plugin recorded how templates were requested (C++
        /// only). Without it, parsing time is not attributed to files and
        /// places.
        requests: bool,
        /// Its share of the build's wall time: each moment is divided equally
        /// among the units that run at that moment.
        share_ns: i64,
        /// GCC's timevars: 'read', 'none' (not collected) or 'unread' (in a
        /// format gnumonic cannot read).
        timevar_status: String,
        /// Parsing time that is in no function body, garbage collection or
        /// gnumonic's own time. request_nodes.outside_est_ns divides it among
        /// places; the part that no sample covers is undivided_ns.
        parse_rest_ns: i64,
        /// The part of parse_rest_ns that no sample covers.
        undivided_ns: i64,
        /// Samples taken of GCC's front end, one per millisecond of its CPU
        /// time.
        samples: i64,
        /// CPU time of the samples taken during preprocessing.
        samples_lexing_ns: i64,
        /// CPU time of the samples that were not kept.
        samples_lost_ns: i64,
        /// The factor from the samples' CPU time to the measured time of the
        /// front end (without garbage collection and gnumonic's own time). Each
        /// *_est_ns is the samples' CPU time multiplied by this factor.
        sample_scale: f64,
    }
}

table! {
    /// One row per unit and precompiled header it uses (with -include).
    PchUses "pch_uses" {
        /// The unit that uses it.
        unit: i32,
        /// The unit that builds it.
        pch_unit: i32,
    }
}

table! {
    /// One row per unit and compilation phase. A unit's phases add up to its
    /// wall time. Phases in order: setup, frontend (preprocessing, parsing,
    /// template instantiation), lowering, ipa, late_ipa, optimize_codegen,
    /// output, finish.
    UnitPhases "unit_phases" {
        /// The unit.
        unit: i32,
        /// The phase.
        phase: String,
        /// The order of the phase, from 0.
        phase_order: i32,
        /// When the phase started, from the start of the build.
        start_ns: i64,
        /// Its duration.
        ns: i64,
        /// Garbage collection that started in the phase.
        gc_ns: i64,
        /// gnumonic's own time in the phase.
        overhead_ns: i64,
    }
}

table! {
    /// gnumonic's own time in each unit, by the plugin hook that spent it.
    PluginHooks "plugin_hooks" {
        /// The unit.
        unit: i32,
        /// The hook.
        what: String,
        /// How many times it ran.
        count: i64,
        /// Its time.
        ns: i64,
    }
}

table! {
    /// One row per garbage collection of GCC's heap. This time is in no pass's
    /// or function body's time.
    GcEvents "gc_events" {
        /// The unit.
        unit: i32,
        /// When it started, from the start of the build.
        start_ns: i64,
        /// Its duration.
        ns: i64,
    }
}

table! {
    /// One row per unit: what makes its measurements incomplete. All zero means
    /// complete.
    UnitHealth "unit_health" {
        /// The unit.
        unit: i32,
        /// Pass-end markers that found no matching pass running (the pass did
        /// not run). Harmless.
        markers_without_pass: i64,
        /// Passes left open when GCC discarded the function they ran on. Their
        /// time ends at the next pass.
        stale_pass_frames: i64,
        /// Function bodies whose end was seen without their start.
        bodies_unmatched: i64,
        /// Function bodies given up because an enclosing body ended first.
        bodies_dropped: i64,
        /// The time of those bodies, which no other body has.
        bodies_dropped_ns: i64,
        /// Function bodies still open at the end of the unit.
        bodies_open: i64,
        /// True when gnumonic started GCC's timevar timer (not -ftime-report on
        /// the command line).
        timer_owned: bool,
        /// The plugin's time at the end of the unit, writing its record.
        finish_ns: i64,
    }
}

table! {
    /// GCC's timevars (-ftime-report), with names normalized over GCC versions:
    /// a tree per unit. GCC omits timevars under about 5 ms.
    Timevars "timevars" {
        /// The unit.
        unit: i32,
        /// The node, numbered within the unit.
        node: i32,
        /// The node above it; null at the top.
        parent: Option<i32>,
        /// The timevar.
        name: String,
        /// Wall time, including the timevars below it.
        incl_wall_ns: i64,
        /// Bytes allocated in GCC's heap while it was active (including bytes
        /// freed later).
        ggc_bytes: i64,
    }
}

table! {
    /// One row per file, including what GCC names like a file but is not one
    /// ("<built-in>").
    Files "files" {
        /// The file: a hash of its path, equal in all sessions.
        file: i64,
        /// Its path.
        path: String,
        /// Its size as read; null if unknown.
        bytes: Option<i64>,
        /// The include directory where the preprocessor found it in most units:
        /// the deepest searched directory (-I, -isystem, the compiler's own)
        /// that contains it. Null for files found next to the including file,
        /// as most sources are.
        found_in: Option<String>,
        /// True when that is a system directory.
        found_system: bool,
        /// Whether the session keeps the file's text as the build read it:
        /// 'kept' (its lines are in source_lines), 'changed' (it changed while
        /// the build read it), 'unreadable', or null when the session has
        /// nothing of it.
        kept: Option<String>,
    }
}

table! {
    /// The lines of the files the session keeps, as the build read them.
    SourceLines "source_lines" {
        /// The file.
        file: i64,
        /// The line number, from 1.
        line: i32,
        /// The text of the line.
        text: String,
    }
}

table! {
    /// The files each unit read through #include, as a tree. A node is one
    /// reading of a file, below the file whose directive read it. At the top
    /// are the files that the unit's source reads.
    IncludeNodes "include_nodes" {
        /// The unit.
        unit: i32,
        /// The node, numbered within the unit.
        node: i32,
        /// The node above it; null at the top.
        parent: Option<i32>,
        /// The file read.
        file: i64,
        /// Preprocessing it (in C++, also lexing), excluding the files it
        /// includes.
        self_ns: i64,
        /// Preprocessing it, including the files it includes.
        incl_ns: i64,
        /// The include directory where the preprocessor found it.
        found_in: Option<String>,
        /// True when that is a system directory.
        system: bool,
        /// Its depth in the tree, from 0.
        depth: i32,
        /// Its position in a preorder walk of the tree.
        pre: i32,
        /// Its position in a postorder walk of the tree.
        post: i32,
    }
}

table! {
    /// For each node of include_nodes, one row per node above it, and one for
    /// itself.
    IncludeClosure "include_closure" {
        /// The unit.
        unit: i32,
        /// The node above (or the node itself).
        ancestor: i32,
        /// The node.
        node: i32,
        /// How many levels above; 0 for the node itself.
        distance: i32,
    }
}

table! {
    /// One row per #include directive in a unit, including directives that read
    /// nothing because the file had been read already (include guard or #pragma
    /// once).
    IncludeDirectives "include_directives" {
        /// The unit.
        unit: i32,
        /// The file that contains the directive.
        from_file: i64,
        /// The line of the directive.
        line: i32,
        /// 'include', 'include_next' or 'import'.
        directive: String,
        /// The name as written.
        spelled: String,
        /// True when the name is in <...>.
        angle: bool,
        /// The file it names; null if unknown.
        to_file: Option<i64>,
        /// True when it read the file.
        read: bool,
        /// The include node it read, if it read one.
        node: Option<i32>,
    }
}

table! {
    /// For each file a unit read, the files reachable from it through the
    /// unit's #include directives (including directives that read nothing), and
    /// the file itself. Different files reach the same files, so sums over
    /// `below` for different files overlap.
    IncludeReach "include_reach" {
        /// The unit.
        unit: i32,
        /// The file.
        file: i64,
        /// A file reachable from it.
        below: i64,
    }
}

table! {
    /// One row per function, the same across the build. The id is a hash of the
    /// function's structure in GCC (scope, name, template arguments,
    /// parameters), so it is equal in all units that compile the same function
    /// (inline functions, template instances) and in all sessions. For other
    /// functions it also includes where the function is defined.
    Functions "functions" {
        /// The function.
        function: i64,
        /// True when the plugin reported the function's structure; otherwise
        /// the id comes from its name and place.
        exact: bool,
        /// Its name, without clone suffixes (".isra.0").
        name: String,
        /// The template it is an instance of, or the function itself when it is
        /// not one (templates.template).
        template: i64,
        /// Where it is defined.
        file: Option<i64>,
        /// The line of its definition.
        line: i32,
        /// The line where its body ends, if known.
        end_line: Option<i32>,
        /// What its body is: 'instance' (of a template), 'template' (a
        /// template's definition), 'source' (defined outside a class), or
        /// 'other' (defined inside a class); null when it has none.
        body_kind: Option<String>,
        /// True when it is declared inline.
        declared_inline: bool,
    }
}

table! {
    /// One row per template, by its name without arguments
    /// ("std::vector<...>::push_back"), and one per function that is not a
    /// template's instance, by its name.
    Templates "templates" {
        /// The template.
        template: i64,
        /// Its name.
        name: String,
        /// True for a template; false for a plain function.
        is_template: bool,
        /// Where it is defined.
        file: Option<i64>,
    }
}

table! {
    /// One row per function per unit that parsed or optimized it. A function's
    /// clones (.isra, .constprop) are separate rows.
    UnitFunctions "unit_functions" {
        /// The unit.
        unit: i32,
        /// The function's number within the unit.
        row: i32,
        /// The function (functions.function).
        function: i64,
        /// GCC's mangled name, if GCC assigned one.
        asm_name: Option<String>,
        /// For a clone (".isra.0", ".constprop.1"), the suffix that
        /// distinguishes it.
        clone_suffix: Option<String>,
        /// Where this unit has it defined. When functions with the same
        /// structure are defined in different files (structs of the same name
        /// in two headers), they are one function, and functions.file is where
        /// it was first seen.
        file: Option<i64>,
        /// The first line of its body here.
        line: i32,
        /// The last line of its body here, if known.
        end_line: Option<i32>,
        /// Optimization passes on it.
        passes_ns: i64,
        /// The part of passes_ns in all_passes: optimizing it and generating
        /// its code, after GCC has seen the whole unit. Only units that output
        /// a copy of the function have it.
        output_ns: i64,
        /// Parsing its body, excluding bodies processed meanwhile and garbage
        /// collection; null without a body.
        self_body_ns: Option<i64>,
        /// Parsing its body, including bodies processed meanwhile.
        incl_body_ns: Option<i64>,
        /// What its body is here (see functions.body_kind).
        body_kind: Option<String>,
        /// True for a constructor or destructor variant that GCC made from
        /// another one.
        body_clone: Option<bool>,
        /// Instructions it compiled to, excluding debug instructions. Zero when
        /// it was inlined everywhere and no copy was output.
        insns: i64,
        /// Copies of its body that inlining left in other functions.
        inlined_copies: i64,
        /// Instructions of those copies.
        inlined_insns: i64,
        /// True for vague linkage: every unit that uses it compiles its own
        /// copy.
        comdat: bool,
        /// True when it is visible outside the unit.
        public: bool,
        /// True when every unit that uses it compiles it (inline functions,
        /// template instances, implicit members).
        everywhere: bool,
        /// How its body came to be processed: a node of request_nodes; null
        /// when no template was involved. A clone has its function's node.
        request_node: Option<i32>,
    }
}

table! {
    /// One row per optimization pass on a function in a unit.
    FunctionPasses "function_passes" {
        /// The unit.
        unit: i32,
        /// The function's row in unit_functions.
        row: i32,
        /// The function (functions.function).
        function: i64,
        /// The pass (pass_nodes.pass).
        pass: i64,
        /// Its time.
        ns: i64,
    }
}

table! {
    /// What inlining left of one function in another: of the instructions of
    /// `into`, those that came from `from`, the outermost inlined function that
    /// they belong to.
    Inlinings "inlinings" {
        /// The unit.
        unit: i32,
        /// The row in unit_functions of the function inlined into.
        into_row: i32,
        /// The row in unit_functions of the inlined function.
        from_row: i32,
        /// The function inlined into.
        into_function: i64,
        /// The inlined function.
        from_function: i64,
        /// How many copies.
        copies: i64,
        /// Their instructions.
        insns: i64,
    }
}

table! {
    /// GCC's optimization pass pipeline as one tree for all units. Each node is
    /// one place of a pass in the pipeline. At the top are the pass lists
    /// (all_lowering_passes, all_small_ipa_passes, all_regular_ipa_passes,
    /// all_late_ipa_passes, all_passes).
    PassNodes "pass_nodes" {
        /// The place in the pipeline: a hash of its pass list, the passes it is
        /// nested in, its name and occurrence.
        pass: i64,
        /// The pass list or pass that it is nested in.
        parent: Option<i64>,
        /// The pass name.
        name: String,
        /// Tells apart places with the same name under one parent, from 0.
        occurrence: i32,
        /// 'gimple', 'rtl', 'simple_ipa' or 'ipa'; null for a pass list.
        kind: Option<String>,
        /// Its depth in the tree, from 0.
        depth: i32,
        /// Its position in a preorder walk of the tree.
        pre: i32,
        /// Its position in a postorder walk of the tree.
        post: i32,
    }
}

table! {
    /// For each node of pass_nodes, one row per node above it, and one for
    /// itself.
    PassClosure "pass_closure" {
        /// The node above (or the node itself).
        ancestor: i64,
        /// The node.
        pass: i64,
        /// How many levels above; 0 for the node itself.
        distance: i32,
    }
}

table! {
    /// One row per pass that a unit ran.
    UnitPasses "unit_passes" {
        /// The unit.
        unit: i32,
        /// The pass (pass_nodes.pass).
        pass: i64,
        /// GCC's static_pass_number.
        static_number: i64,
        /// How many times it ran.
        count: i64,
        /// Its time, excluding nested passes and garbage collection.
        self_ns: i64,
        /// Garbage collection during it.
        gc_ns: i64,
        /// Its time, including nested passes.
        incl_ns: i64,
    }
}

table! {
    /// One row per thing that templates make, the same across the build: an
    /// instance of a function, class or variable template with its arguments,
    /// or a matching of template arguments (overload resolution, partial
    /// specializations, alias templates).
    Instances "instances" {
        /// The instance.
        instance: i64,
        /// 'function', 'class', 'match' or 'variable'.
        kind: String,
        /// Its template (templates.template).
        template: i64,
        /// Its name.
        name: String,
        /// The template arguments, as far as known ("?" for an unknown one).
        arguments: String,
        /// Where its template is defined.
        file: Option<i64>,
        /// The line.
        line: i32,
    }
}

table! {
    /// One row per instance that a unit made. Exact; matchings are not listed.
    UnitInstances "unit_instances" {
        /// The unit.
        unit: i32,
        /// The instance.
        instance: i64,
    }
}

table! {
    /// How templates came to be processed in each unit, as GCC reports in
    /// errors ("required from here"): trees of requests, each node requested by
    /// the node above it, starting from places in the source. GCC reports only
    /// the first request for an instance. Each node carries the samples of the
    /// front end taken there.
    RequestNodes "request_nodes" {
        /// The unit.
        unit: i32,
        /// The node, numbered within the unit.
        node: i32,
        /// The node above it; null at the top.
        parent: Option<i32>,
        /// 'function', 'class', 'match' (of template arguments) or 'variable'
        /// for an instance; 'place' for a place in the source where requests
        /// start; 'file' for samples taken in a file outside any request.
        kind: String,
        /// The instance, for an instance node.
        instance: Option<i64>,
        /// For a place or file node: the file.
        file: Option<i64>,
        /// For a place node: the line.
        line: Option<i32>,
        /// For a place node: the innermost function whose body contains the
        /// line.
        function: Option<i64>,
        /// The samples taken at this node (not below it).
        samples: i64,
        /// Their CPU time.
        cpu_ns: i64,
        /// The time estimated from them.
        est_ns: i64,
        /// The part of the samples taken while no function body was being
        /// parsed.
        outside_samples: i64,
        /// Their CPU time.
        outside_cpu_ns: i64,
        /// The time estimated from them: a part of the unit's parse_rest_ns, so
        /// that it adds up with the measured bodies.
        outside_est_ns: i64,
        /// Its depth in the tree, from 0.
        depth: i32,
        /// Its position in a preorder walk of the tree.
        pre: i32,
        /// Its position in a postorder walk of the tree.
        post: i32,
        /// The way from the top to this node: equal in units that took the same
        /// way.
        path_id: i64,
        /// The node at the top of its tree.
        root_node: i32,
        /// Where instances of a template request instances of the same
        /// template, the topmost of them (or a place itself): one step of the
        /// way.
        fold_node: i32,
    }
}

table! {
    /// For each node of request_nodes, one row per node above it, and one for
    /// itself.
    RequestClosure "request_closure" {
        /// The unit.
        unit: i32,
        /// The node above (or the node itself).
        ancestor: i32,
        /// The node.
        node: i32,
        /// How many levels above; 0 for the node itself.
        distance: i32,
    }
}

/// Every table, in the order `gnumonic schema` tells them.
/// Of ALL, the indexes: what is told by other tables, kept so that questions
/// of what is below or above a node are joins.
pub const INDEXES: &[&str] = &[
    IncludeClosure::NAME,
    IncludeReach::NAME,
    PassClosure::NAME,
    RequestClosure::NAME,
];

pub const ALL: &[TableDoc] = &[
    Build::DOC,
    Compilers::DOC,
    UnmeasuredCompilers::DOC,
    UnreadableRecords::DOC,
    Units::DOC,
    PchUses::DOC,
    UnitPhases::DOC,
    PluginHooks::DOC,
    GcEvents::DOC,
    UnitHealth::DOC,
    Timevars::DOC,
    Files::DOC,
    SourceLines::DOC,
    IncludeNodes::DOC,
    IncludeClosure::DOC,
    IncludeDirectives::DOC,
    IncludeReach::DOC,
    Functions::DOC,
    Templates::DOC,
    UnitFunctions::DOC,
    FunctionPasses::DOC,
    Inlinings::DOC,
    PassNodes::DOC,
    PassClosure::DOC,
    UnitPasses::DOC,
    Instances::DOC,
    UnitInstances::DOC,
    RequestNodes::DOC,
    RequestClosure::DOC,
];
