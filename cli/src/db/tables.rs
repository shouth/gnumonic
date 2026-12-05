// SPDX-License-Identifier: Apache-2.0
//
// The tables of a session's database (db/<name>.parquet).
//
// Rules that every table keeps:
// - Times are nanoseconds. `*_ns` is measured; `*_est_ns` is estimated from
//   the front end's samples (scaled to the unit's measured front end) and
//   comes with how many samples it is of. Times of a run are from the start
//   of the build.
// - Fact tables have times that add up: a row's time is its own, not with
//   what is below it. Where a table has both, `self_*` is without what is
//   below and `incl_*` with it.
// - `run` is a compiler process (runs.run). Ids of what is the same over the
//   build (file, function, template, instance, pass, compiler) are 64-bit hashes of
//   what tells it apart; a node is numbered within its run.
// - Paths are absolute and normalized, as the compilers saw them.

use super::table::{TableDoc, table};

table! {
    /// The build: one row.
    Build "build" {
        /// The command that was measured.
        command: Vec<String>,
        /// The directory it ran in.
        cwd: String,
        /// Its wall time: to when it ended, or, when that was not seen, when the
        /// last compiler ended.
        wall_ns: i64,
        /// Whether it was seen to end.
        finished: bool,
        /// When it started, in seconds since the Unix epoch.
        started_at: i64,
        exit_code: Option<i32>,
        exit_signal: Option<i32>,
        /// Processors of the machine.
        cpus: i32,
        /// Of all compiler runs (also those a report leaves out): the time while
        /// any ran, the most that ran at once, the largest sum of the peak memory
        /// of runs running at once (an upper bound: peaks need not coincide), and
        /// their wall times summed.
        busy_ns: i64,
        max_parallelism: i32,
        max_concurrent_rss_bytes: i64,
        runs_wall_ns: i64,
        /// Whether ccache was in the build.
        ccache: bool,
        /// How GCC's timevars were collected (auto, on, off).
        timevar_mode: String,
        /// The directory of the sources of the build's units, when they share one
        /// that tells something.
        sources_root: Option<String>,
        /// The version of gnumonic that made this database.
        gnumonic_version: String,
        /// The version of these tables (gnumonic.db/N).
        schema: String,
    }
}

table! {
    /// Versions of GCC that ran in the build.
    Compilers "compilers" {
        compiler: i64,
        version: String,
        revision: Option<String>,
        /// The compiler proper, e.g. cc1plus.
        frontend: Option<String>,
    }
}

table! {
    /// Compilers of the build that gnumonic could not measure.
    UnmeasuredCompilers "unmeasured_compilers" {
        version: String,
        target: String,
        reason: String,
    }
}

table! {
    /// Records of compiler runs that could not be read (cut off by a crash, say).
    UnreadableRecords "unreadable_records" {
        path: String,
    }
}

table! {
    /// Compiler processes: every run of a compiler proper (cc1, cc1plus, lto1...).
    Runs "runs" {
        /// Numbered by when they started.
        run: i32,
        /// "unit", or "check": a build system's run to find out about the compiler
        /// and the system (CMake's try_compile), not of the project.
        kind: String,
        /// The source compiled (files.file); null for none.
        source: Option<i64>,
        /// The precompiled header it makes (files.file of the header), if any.
        pch_makes: Option<i64>,
        cwd: String,
        argv: Vec<String>,
        /// The options that describe the compile, without per-file paths (outputs,
        /// dependency files), paths relative to build.sources_root.
        options: Vec<String>,
        /// Of a source compiled more than once: what tells this compile apart (the
        /// options the others do not have, or else its object's directory).
        variant: Option<String>,
        compiler: i64,
        /// GCC's name of the language, e.g. "GNU C++17".
        language: Option<String>,
        pid: i64,
        ppid: i64,
        start_ns: i64,
        end_ns: i64,
        user_ns: i64,
        sys_ns: i64,
        peak_rss_bytes: i64,
        /// Whether it ended with errors.
        errors: bool,
        /// Garbage collection of GCC's heap in it.
        gc_ns: i64,
        /// Whether the plugin recorded how templates came to be processed (C++):
        /// without, the front end is not told by files and places.
        requests: bool,
        /// Its share of the build's wall time: each instant divided among the
        /// compiler runs running then.
        share_ns: i64,
        /// GCC's timevars: "read", "none" (not collected) or "unread" (a format
        /// gnumonic does not know).
        timevar_status: String,
        /// The front end's time that is in no function body, no preprocessing, no
        /// garbage collection and not gnumonic's own: what request_nodes'
        /// outside_est_ns divide. When no samples tell of it, all of it is
        /// undivided_ns.
        front_rest_ns: i64,
        undivided_ns: i64,
        /// Samples taken of the front end, every millisecond of its CPU time.
        samples: i64,
        /// CPU time of the samples taken while preprocessing, and of those not kept.
        samples_lexing_ns: i64,
        samples_lost_ns: i64,
        /// From the samples' CPU time to the measured time of the front end
        /// (without garbage collection and gnumonic's own time): `*_est_ns` are
        /// the samples' CPU time times this.
        front_scale: f64,
    }
}

table! {
    /// The runs whose precompiled headers each run uses (with -include).
    PchUses "pch_uses" {
        run: i32,
        /// The run that makes it.
        pch_run: i32,
    }
}

table! {
    /// Each run's time by phase of compiling, which add up to its wall time.
    /// Phases: setup, frontend (preprocessing, parsing, template instantiation),
    /// lowering, ipa, late_ipa, optimize_codegen, output, finish.
    RunPhases "run_phases" {
        run: i32,
        phase: String,
        /// The order of the phase, from 0.
        phase_order: i32,
        start_ns: i64,
        ns: i64,
        /// Garbage collection that started in the phase.
        gc_ns: i64,
        /// gnumonic's own time in the phase.
        overhead_ns: i64,
    }
}

table! {
    /// gnumonic's own time in a run, by what for.
    PluginHooks "plugin_hooks" {
        run: i32,
        what: String,
        count: i64,
        ns: i64,
    }
}

table! {
    /// Garbage collections of GCC's heap. Their time is in no pass's or body's time.
    GcEvents "gc_events" {
        run: i32,
        start_ns: i64,
        ns: i64,
    }
}

table! {
    /// What makes a run's measurements less than whole.
    RunHealth "run_health" {
        run: i32,
        markers_without_pass: i64,
        stale_pass_frames: i64,
        /// Function bodies whose end was seen without a start.
        bodies_unmatched: i64,
        /// Bodies given up because an enclosing one ended first, and their time,
        /// which no other body has.
        bodies_dropped: i64,
        bodies_dropped_ns: i64,
        /// Bodies still open at the end.
        bodies_open: i64,
        timer_owned: bool,
        finish_ns: i64,
    }
}

table! {
    /// GCC's timevars (-ftime-report), normalized over GCC versions: a tree per
    /// run. GCC leaves out those under about 5 ms.
    Timevars "timevars" {
        run: i32,
        node: i32,
        parent: Option<i32>,
        name: String,
        /// With its children.
        incl_wall_ns: i64,
        /// Bytes allocated in GCC's heap while it was active (also what was freed).
        ggc_bytes: i64,
    }
}

table! {
    /// Files, and what GCC calls files that are not ("<built-in>").
    Files "files" {
        file: i64,
        path: String,
        /// Its size as read; null when not known.
        bytes: Option<i64>,
        /// Where the preprocessor found it, in most runs that read it: the
        /// deepest directory it searched (-I, -isystem, the compiler's own)
        /// that has it; null beside the sources (in none), as units' sources
        /// mostly are. Of the build's own headers and those of libraries it
        /// carries, as the build tells them apart.
        found_in: Option<String>,
        /// Whether that is a system directory.
        found_system: bool,
        /// Whether the session keeps it as the build read it ("kept"; then its
        /// lines are in source_lines), or "changed" while the build read it, or
        /// "unreadable"; null when the session has nothing of it.
        kept: Option<String>,
    }
}

table! {
    /// The lines of the files the session keeps, as the build read them.
    SourceLines "source_lines" {
        file: i64,
        /// From 1.
        line: i32,
        text: String,
    }
}

table! {
    /// The files each run read by #include, as a tree: a node per time a file
    /// was read, below the file whose directive read it; at the top, those the
    /// main file (the run's source) reads.
    IncludeNodes "include_nodes" {
        run: i32,
        node: i32,
        parent: Option<i32>,
        file: i64,
        /// Preprocessing it (in C++ also lexing), without what it includes.
        self_ns: i64,
        /// With what it includes.
        incl_ns: i64,
        /// The directory searched where the preprocessor found it, and whether that
        /// is a system directory.
        found_in: Option<String>,
        system: bool,
        depth: i32,
        pre: i32,
        post: i32,
    }
}

table! {
    /// Of include_nodes: each node with each node above it and itself.
    IncludeClosure "include_closure" {
        run: i32,
        ancestor: i32,
        node: i32,
        distance: i32,
    }
}

table! {
    /// Every #include directive of a run, also those that read nothing (the file
    /// had been read under an include guard or #pragma once).
    IncludeDirectives "include_directives" {
        run: i32,
        /// The file it is in.
        from_file: i64,
        line: i32,
        /// "include", "include_next" or "import".
        directive: String,
        /// The name as written, and whether in <...>.
        spelled: String,
        angle: bool,
        /// The file it names; null when that is not known.
        to_file: Option<i64>,
        /// Whether it read the file.
        read: bool,
        /// The include node it read, if it did.
        node: Option<i32>,
    }
}

table! {
    /// What is below each file a run read: the files reached from it along the
    /// run's #include directives, also those that read nothing, and the file
    /// itself. Different files reach the same ones: sums over `below` of
    /// different files overlap.
    IncludeReach "include_reach" {
        run: i32,
        file: i64,
        below: i64,
    }
}

table! {
    /// Functions, the same over the build. `function` is GCC's structure of the
    /// function (scope, name, template arguments, parameters...), hashed by the
    /// plugin; of one that every unit compiles alike (inline, a template's
    /// instance) the same in all units, of others also by where it is defined.
    Functions "functions" {
        function: i64,
        /// Whether the plugin told the function's structure; else it is told by
        /// its name and place.
        exact: bool,
        /// Without the suffixes of clones (".isra.0").
        name: String,
        /// The template it is of, or the function itself (templates.template).
        template: i64,
        file: Option<i64>,
        line: i32,
        /// The line its body ends at, if known.
        end_line: Option<i32>,
        /// What its body is: "instance" of a template, "template" (a template's
        /// definition), "source" (defined outside of a class) or "other"; null
        /// without one.
        body_kind: Option<String>,
        declared_inline: bool,
    }
}

table! {
    /// Templates by their name without arguments ("std::vector<...>::push_back"),
    /// and functions that are not of one, by their name.
    Templates "templates" {
        template: i64,
        name: String,
        is_template: bool,
        /// Where it is defined, as its functions are.
        file: Option<i64>,
    }
}

table! {
    /// The functions each run parsed or optimized.
    RunFunctions "run_functions" {
        run: i32,
        /// The function's number in the run.
        row: i32,
        /// functions.function
        function: i64,
        /// GCC's mangled name, when it had given one.
        asm_name: Option<String>,
        /// Of a clone (".isra.0", ".constprop.1"), what tells it from the function.
        clone_suffix: Option<String>,
        /// Where this run has it defined: the file, and the lines its body
        /// spans. Functions of the same structure defined in different files
        /// (a struct of the same name in two headers) are one function, whose
        /// functions.file is where it was first seen.
        file: Option<i64>,
        line: i32,
        end_line: Option<i32>,
        /// The optimization passes' time on it.
        passes_ns: i64,
        /// The part of passes_ns in all_passes, where GCC optimizes and generates
        /// a function's code after looking at the whole unit.
        main_ns: i64,
        /// The front end's time in its body, without the bodies processed while
        /// this one was and garbage collection; null without a body.
        self_body_ns: Option<i64>,
        /// With those bodies.
        incl_body_ns: Option<i64>,
        /// What its body is here, as functions.body_kind.
        body_kind: Option<String>,
        /// A constructor's or destructor's variant made from another one.
        body_clone: Option<bool>,
        /// Instructions it was compiled to (but debug ones).
        insns: i64,
        /// Copies of its body that inlining left in others, and their instructions.
        inlined_copies: i64,
        inlined_insns: i64,
        /// Vague linkage: every unit that uses it compiles a copy.
        comdat: bool,
        public: bool,
        /// Every unit that uses it compiles it (inline, an instance, implicit).
        everywhere: bool,
        /// How its body came to be processed: a node of request_nodes; null when
        /// no template is involved. A copy GCC made of a function (.isra,
        /// .constprop) has its function's.
        request_node: Option<i32>,
        /// Where the code is that caused it, where its body and optimization are
        /// told: an instance where it is requested first (the place at the top of
        /// its way, the line, the innermost function around), else where it is
        /// defined (and the function itself). A clone (.isra, .constprop) is where
        /// its function is. Null for a function with no body and no optimization.
        placed_file: Option<i64>,
        placed_line: Option<i32>,
        placed_function: Option<i64>,
        /// Whether that is the file itself, not instances its lines request.
        placed_itself: bool,
    }
}

table! {
    /// The time of each optimization pass on each function.
    FunctionPasses "function_passes" {
        run: i32,
        row: i32,
        /// functions.function
        function: i64,
        pass: i64,
        ns: i64,
    }
}

table! {
    /// What inlining left of functions in others: of the instructions of `into`,
    /// those of `from`, the outermost function inlined that an instruction is of.
    Inlinings "inlinings" {
        run: i32,
        into_row: i32,
        from_row: i32,
        into_function: i64,
        from_function: i64,
        copies: i64,
        insns: i64,
    }
}

table! {
    /// GCC's pass pipeline as one tree for all runs: a node per pass instance,
    /// told by its pass list, the passes it is nested in and its name, with an
    /// occurrence number where a name comes again under one parent. At the top
    /// are the pass lists.
    PassNodes "pass_nodes" {
        pass: i64,
        parent: Option<i64>,
        name: String,
        occurrence: i32,
        /// "gimple", "rtl", "simple_ipa" or "ipa"; null for a pass list.
        kind: Option<String>,
        depth: i32,
        pre: i32,
        post: i32,
    }
}

table! {
    /// Of pass_nodes: each node with each node above it and itself.
    PassClosure "pass_closure" {
        ancestor: i64,
        pass: i64,
        distance: i32,
    }
}

table! {
    /// The passes each run ran.
    RunPasses "run_passes" {
        run: i32,
        pass: i64,
        /// GCC's static_pass_number.
        static_number: i64,
        /// How many times it ran.
        count: i64,
        /// Without nested passes and garbage collection.
        self_ns: i64,
        gc_ns: i64,
        /// With nested passes.
        incl_ns: i64,
    }
}

table! {
    /// What templates make: a function's, class's or variable's instance with
    /// its arguments, or the matching of a template's arguments (overload
    /// resolution, partial specializations, aliases), the same over the build.
    Instances "instances" {
        instance: i64,
        /// "function", "class", "match" or "variable".
        kind: String,
        template: i64,
        name: String,
        /// The template arguments as far as they are known ("?" for one that is not).
        arguments: String,
        file: Option<i64>,
        line: i32,
    }
}

table! {
    /// The instances that each run made, exactly (of matching, none).
    RunInstances "run_instances" {
        run: i32,
        instance: i64,
    }
}

table! {
    /// How templates came to be processed in each run, as GCC tells in errors
    /// ("required from here"): trees of requests, each of what the one above
    /// needed, from places in the source. GCC tells only the first to need an
    /// instance. With the front end's samples taken at each.
    RequestNodes "request_nodes" {
        run: i32,
        node: i32,
        parent: Option<i32>,
        /// What the node is: "function", "class", "match" (of a template's
        /// arguments), "variable", "place" (where requests start) or "file"
        /// (samples taken in a file outside of any request).
        kind: String,
        instance: Option<i64>,
        /// Of a place or file: where.
        file: Option<i64>,
        line: Option<i32>,
        /// The samples taken there (not below), their CPU time, and the time
        /// estimated from them.
        samples: i64,
        cpu_ns: i64,
        est_ns: i64,
        /// The part of those taken while no function body was being processed, and
        /// the time estimated from them: of the run's front_rest_ns, so that it
        /// adds up with the measured bodies.
        outside_samples: i64,
        outside_cpu_ns: i64,
        outside_est_ns: i64,
        /// Where the way to it starts in the source: the place at the top (its file
        /// and line), and the innermost function whose body that line is in.
        place_file: Option<i64>,
        place_line: Option<i32>,
        place_function: Option<i64>,
        /// Whether an instance is on the way from the top to it, itself included:
        /// else it is of the place's file itself.
        on_instance: bool,
        depth: i32,
        pre: i32,
        post: i32,
        /// What is on the way from the top: the same in runs that took the same way.
        path_id: i64,
        /// The node at the top of its tree.
        root_node: i32,
        /// Where a template's instances request instances of the same template (or
        /// a place itself), the topmost of those: one step of the way.
        fold_node: i32,
    }
}

table! {
    /// Of request_nodes: each node with each node above it and itself.
    RequestClosure "request_closure" {
        run: i32,
        ancestor: i32,
        node: i32,
        distance: i32,
    }
}

/// Every table, in the order `gnumonic schema` tells them.
pub const ALL: &[TableDoc] = &[
    Build::DOC,
    Compilers::DOC,
    UnmeasuredCompilers::DOC,
    UnreadableRecords::DOC,
    Runs::DOC,
    PchUses::DOC,
    RunPhases::DOC,
    PluginHooks::DOC,
    GcEvents::DOC,
    RunHealth::DOC,
    Timevars::DOC,
    Files::DOC,
    SourceLines::DOC,
    IncludeNodes::DOC,
    IncludeClosure::DOC,
    IncludeDirectives::DOC,
    IncludeReach::DOC,
    Functions::DOC,
    Templates::DOC,
    RunFunctions::DOC,
    FunctionPasses::DOC,
    Inlinings::DOC,
    PassNodes::DOC,
    PassClosure::DOC,
    RunPasses::DOC,
    Instances::DOC,
    RunInstances::DOC,
    RequestNodes::DOC,
    RequestClosure::DOC,
];
