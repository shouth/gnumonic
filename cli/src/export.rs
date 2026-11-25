// SPDX-License-Identifier: Apache-2.0
//
// `gnumonic export`: the session's data as flat tables for other tools.
//
// CSV with a header row, one file per table, strings resolved. DuckDB,
// pandas, polars and SQLite read them directly, e.g.
//
//   duckdb -c "select name, sum(passes_ns) from 'functions.csv'
//              group by 1 order by 2 desc limit 10"
//
// Rows of different tables are joined on `unit`, the unit's index in
// units.csv. Passes are pass instances (a name can occur at several places in
// GCC's pipeline), `pass` their index in the unit and `parent` the enclosing
// instance's; function_passes.csv joins functions.csv on (unit, function) and
// passes.csv on (unit, pass).

use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::invocation::{Body, Invocation, Phase};
use crate::{checks, summary};

pub struct Args {
    pub session: Option<PathBuf>,
    pub out: PathBuf,
}

pub fn run(args: Args) -> Result<()> {
    let dir = match args.session {
        Some(dir) => dir,
        None => summary::latest_session(&std::env::current_dir()?)?,
    };
    let (_, records, _) = summary::load(&dir)?;
    fs::create_dir_all(&args.out)
        .with_context(|| format!("cannot create {}", args.out.display()))?;
    write_tables(&args.out, &records)?;
    println!(
        "wrote units, functions, function_passes, includes, include_directives, passes, gc_events, plugin_time and timevars tables ({} units) to {}",
        records.len(),
        args.out.display()
    );
    Ok(())
}

pub fn write_tables(out: &Path, records: &[Invocation]) -> Result<()> {
    units(out, records)?;
    functions(out, records)?;
    includes(out, records)?;
    include_directives(out, records)?;
    plugin_time(out, records)?;
    passes(out, records)?;
    gc_events(out, records)?;
    timevars(out, records)?;
    Ok(())
}

fn units(out: &Path, records: &[Invocation]) -> Result<()> {
    let mut units = Table::create(out, "units.csv")?;
    let mut header = vec![
        "unit",
        "main_input",
        "cwd",
        "frontend",
        "gcc_version",
        "language",
        "pid",
        "ppid",
        "start_ns",
        "end_ns",
        "wall_ns",
        "user_ns",
        "sys_ns",
        "peak_rss_bytes",
        "gc_count",
        "gc_ns",
        "errors",
        "configure_check",
    ];
    let phase_columns: Vec<String> = Phase::ALL
        .iter()
        .map(|p| format!("{}_ns", p.name()))
        .collect();
    header.extend(phase_columns.iter().map(String::as_str));
    header.push("argv");
    units.row(&header)?;
    for (u, r) in records.iter().enumerate() {
        let mut row = vec![
            u.to_string(),
            r.unit.main_input.clone().unwrap_or_default(),
            r.process.cwd.clone(),
            r.gcc.frontend.clone().unwrap_or_default(),
            r.gcc.version.clone(),
            r.gcc.language.clone().unwrap_or_default(),
            r.process.pid.to_string(),
            r.process.ppid.to_string(),
            r.time.start_ns.to_string(),
            r.time.end_ns.to_string(),
            r.time.wall_ns().to_string(),
            r.time.user_ns.to_string(),
            r.time.sys_ns.to_string(),
            r.memory.peak_rss_bytes.to_string(),
            r.gc.count.to_string(),
            r.gc.wall_ns.to_string(),
            r.status.errors.to_string(),
            checks::is_check(r).to_string(),
        ];
        row.extend(r.phases().into_iter().map(|(_, ns)| ns.to_string()));
        row.push(r.process.argv.join(" "));
        units.row(&row)?;
    }
    units.finish()
}

fn functions(out: &Path, records: &[Invocation]) -> Result<()> {
    let mut functions = Table::create(out, "functions.csv")?;
    functions.row(&[
        "unit",
        "function",
        "name",
        "mangled_name",
        "file",
        "line",
        "passes_ns",
        // The front end's time in the function's body (empty without one).
        "body_kind",
        "body_clone",
        "body_inclusive_ns",
        "body_self_ns",
        "comdat",
        "public",
        "declared_inline",
    ])?;
    let mut function_passes = Table::create(out, "function_passes.csv")?;
    function_passes.row(&["unit", "function", "pass", "self_ns"])?;
    for (u, r) in records.iter().enumerate() {
        for (i, f) in r.functions.iter().enumerate() {
            for &(pass, ns) in f.pass_times {
                function_passes.row(&[
                    u.to_string(),
                    i.to_string(),
                    pass.to_string(),
                    ns.to_string(),
                ])?;
            }
            let body = |get: &dyn Fn(&Body) -> String| f.body.as_ref().map(get).unwrap_or_default();
            functions.row(&[
                u.to_string(),
                i.to_string(),
                f.name.to_owned(),
                f.asm_name.unwrap_or_default().to_owned(),
                f.file.unwrap_or_default().to_owned(),
                f.line.to_string(),
                f.passes_ns.to_string(),
                body(&|b| b.kind.name().to_owned()),
                body(&|b| b.clone.to_string()),
                body(&|b| b.inclusive_ns.to_string()),
                body(&|b| b.self_ns.to_string()),
                f.comdat.to_string(),
                f.public.to_string(),
                f.declared_inline.to_string(),
            ])?;
        }
    }
    functions.finish()?;
    function_passes.finish()
}

fn includes(out: &Path, records: &[Invocation]) -> Result<()> {
    let mut includes = Table::create(out, "includes.csv")?;
    includes.row(&[
        "unit",
        "node",
        "file",
        "parent_node",
        "preprocess_ns",
        "bytes",
    ])?;
    for (u, r) in records.iter().enumerate() {
        let Some(inc) = &r.includes else { continue };
        for (n, &(file, parent, ns)) in inc.nodes.iter().enumerate() {
            let f = inc.files.get(file);
            includes.row(&[
                u.to_string(),
                n.to_string(),
                f.map(|f| f.path.clone()).unwrap_or_default(),
                if parent < 0 {
                    String::new()
                } else {
                    parent.to_string()
                },
                ns.to_string(),
                f.and_then(|f| f.bytes)
                    .map(|b| b.to_string())
                    .unwrap_or_default(),
            ])?;
        }
    }
    includes.finish()
}

/// Every #include directive; `file` is what it names (empty when
/// gnumonic could not tell, see include_graph), `read` whether it read it.
fn include_directives(out: &Path, records: &[Invocation]) -> Result<()> {
    let mut directives = Table::create(out, "include_directives.csv")?;
    directives.row(&[
        "unit",
        "includer",
        "line",
        "directive",
        "name",
        "angle",
        "read",
        "file",
    ])?;
    for (u, r) in records.iter().enumerate() {
        for e in crate::include_graph::edges(r) {
            directives.row(&[
                u.to_string(),
                e.from.display().to_string(),
                e.line.to_string(),
                e.directive,
                e.name,
                e.angle.to_string(),
                e.read.to_string(),
                e.to.map(|p| p.display().to_string()).unwrap_or_default(),
            ])?;
        }
    }
    directives.finish()
}

/// gnumonic's own time, by what for; writing the record is after the unit's
/// end, the rest is within its time.
fn plugin_time(out: &Path, records: &[Invocation]) -> Result<()> {
    let mut own = Table::create(out, "plugin_time.csv")?;
    own.row(&["unit", "what", "count", "ns"])?;
    for (u, r) in records.iter().enumerate() {
        let write = ("write_record".to_owned(), 1, r.diagnostics.finish_ns);
        for (what, count, ns) in r.own.hooks.iter().chain([&write]) {
            own.row(&[
                u.to_string(),
                what.clone(),
                count.to_string(),
                ns.to_string(),
            ])?;
        }
    }
    own.finish()
}

fn passes(out: &Path, records: &[Invocation]) -> Result<()> {
    let mut passes = Table::create(out, "passes.csv")?;
    passes.row(&[
        "unit",
        "pass",
        "name",
        "type",
        "list",
        "parent",
        "instance",
        "count",
        "inclusive_ns",
        "self_ns",
        "gc_ns",
    ])?;
    for (u, r) in records.iter().enumerate() {
        for (i, p) in r.passes.iter().enumerate() {
            passes.row(&[
                u.to_string(),
                i.to_string(),
                p.name.clone(),
                p.kind.clone(),
                p.list.clone(),
                p.parent.to_string(),
                p.instance.to_string(),
                p.count.to_string(),
                p.inclusive_ns.to_string(),
                p.self_ns.to_string(),
                p.gc_ns.to_string(),
            ])?;
        }
    }
    passes.finish()
}

fn gc_events(out: &Path, records: &[Invocation]) -> Result<()> {
    let mut gc_events = Table::create(out, "gc_events.csv")?;
    gc_events.row(&["unit", "start_ns", "ns"])?;
    for (u, r) in records.iter().enumerate() {
        for &(start, ns) in &r.gc.events {
            gc_events.row(&[
                u.to_string(),
                start.saturating_sub(r.time.start_ns).to_string(),
                ns.to_string(),
            ])?;
        }
    }
    gc_events.finish()
}

fn timevars(out: &Path, records: &[Invocation]) -> Result<()> {
    let mut timevars = Table::create(out, "timevars.csv")?;
    timevars.row(&["unit", "name", "parent", "wall_ns", "ggc_bytes"])?;
    for (u, r) in records.iter().enumerate() {
        for t in r.timevars().unwrap_or_default() {
            timevars.row(&[
                u.to_string(),
                t.name.clone(),
                String::new(),
                t.wall_ns.to_string(),
                t.ggc_bytes.to_string(),
            ])?;
            for c in &t.children {
                timevars.row(&[
                    u.to_string(),
                    c.name.clone(),
                    t.name.clone(),
                    c.wall_ns.to_string(),
                    c.ggc_bytes.to_string(),
                ])?;
            }
        }
    }
    timevars.finish()
}

struct Table {
    path: PathBuf,
    out: BufWriter<fs::File>,
}

impl Table {
    fn create(dir: &Path, name: &str) -> Result<Self> {
        let path = dir.join(name);
        let file =
            fs::File::create(&path).with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Table {
            path,
            out: BufWriter::new(file),
        })
    }

    fn row<S: AsRef<str>>(&mut self, cells: &[S]) -> Result<()> {
        let mut line = String::new();
        for (i, cell) in cells.iter().enumerate() {
            if i > 0 {
                line.push(',');
            }
            line.push_str(&quote(cell.as_ref()));
        }
        line.push('\n');
        self.out
            .write_all(line.as_bytes())
            .with_context(|| format!("cannot write {}", self.path.display()))
    }

    fn finish(mut self) -> Result<()> {
        self.out
            .flush()
            .with_context(|| format!("cannot write {}", self.path.display()))
    }
}

/// RFC 4180: quote fields containing a comma, quote or line break.
fn quote(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\"")).into()
    } else {
        s.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote("std::map<int, int>"), "\"std::map<int, int>\"");
        assert_eq!(quote("say \"hi\""), "\"say \"\"hi\"\"\"");
    }
}
