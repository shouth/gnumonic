// SPDX-License-Identifier: Apache-2.0
//
// The text report's data, as the views have it.

use anyhow::{Context, Result};
use datafusion::arrow::array::{Array, AsArray, RecordBatch};
use datafusion::arrow::compute::{cast, concat_batches};
use datafusion::arrow::datatypes::{DataType, Float64Type, Int64Type};

use super::query::Db;
use crate::headers::Time;
use crate::invocation::Phase;
use crate::report::Data;
use crate::requests::TemplateFact;
use crate::summary::{
    BuildStats, Compiler, Health, LeftOut, PassTotal, SessionExit, TimevarTotal, UnitStats,
    UnmeasuredCompiler,
};
use crate::view::{FunctionFact, HeaderFact};

/// Of the views, a list or each list's `top` rows.
pub fn data(db: &Db, scope: Option<crate::scope::Named>, top: usize) -> Result<Data> {
    let b = Rows::of(db, "select * from build_overview")?;
    let exit = match (b.int_opt("exit_code", 0), b.int_opt("exit_signal", 0)) {
        _ if !b.boolean("finished", 0) => None,
        (Some(code), _) => Some(SessionExit::Code(code as i32)),
        (_, Some(signal)) => Some(SessionExit::Signal(signal as i32)),
        _ => None,
    };
    let build = BuildStats {
        wall_ns: b.u64("wall_ns", 0),
        cpus: b.u64("cpus", 0) as usize,
        compiler_runs: b.u64("runs", 0) as usize,
        failed_runs: b.u64("failed_runs", 0) as usize,
        compiler_wall_ns: b.u64("compile_ns", 0),
        compiler_cpu_ns: b.u64("cpu_ns", 0),
        gc_ns: b.u64("gc_ns", 0),
        compiler_busy_ns: b.u64("busy_ns", 0),
        average_parallelism: b.float("average_parallelism", 0),
        max_parallelism: b.u64("max_parallelism", 0) as usize,
        max_peak_rss_bytes: b.u64("max_peak_rss_bytes", 0),
        max_concurrent_rss_bytes: b.u64("max_concurrent_rss_bytes", 0),
    };

    let u = Rows::of(
        db,
        &format!(
            "select name, wall_ns, share_ns, front_ns, peak_rss_bytes, errors from unit_cost \
             order by wall_ns desc, run limit {top}"
        ),
    )?;
    let units = (0..u.len())
        .map(|i| UnitStats {
            index: i,
            source: u.text("name", i),
            variant: None,
            wall_ns: u.u64("wall_ns", i),
            attributed_ns: u.u64("share_ns", i),
            peak_rss_bytes: u.u64("peak_rss_bytes", i),
            phases: Phase::ALL.map(|p| match p {
                Phase::Frontend => (p, u.u64("front_ns", i)),
                _ => (p, 0),
            }),
            errors: u.boolean("errors", i),
        })
        .collect();

    let p = Rows::of(db, "select phase, ns from phase_cost order by phase_order")?;
    let phases = (0..p.len())
        .filter_map(|i| {
            let name = p.text("phase", i);
            let phase = Phase::ALL.into_iter().find(|ph| ph.name() == name)?;
            Some((phase, p.u64("ns", i)))
        })
        .collect();

    let p = Rows::of(
        db,
        &format!(
            "select name, self_ns, units from pass_cost order by self_ns desc, name limit {top}"
        ),
    )?;
    let passes = (0..p.len())
        .map(|i| PassTotal {
            name: p.text("name", i),
            self_ns: p.u64("self_ns", i),
            units: p.u64("units", i) as usize,
        })
        .collect();

    let c = Rows::of(
        db,
        "select version, runs from compiler_runs order by runs desc, version",
    )?;
    let compilers = (0..c.len())
        .map(|i| Compiler {
            version: c.text("version", i),
            runs: c.u64("runs", i) as usize,
        })
        .collect();

    let t = Rows::of(
        db,
        &format!(
            "select name, wall_ns, ggc_bytes from timevar_cost order by wall_ns desc, name limit {top}"
        ),
    )?;
    let timevars = (0..t.len())
        .map(|i| TimevarTotal {
            name: t.text("name", i),
            wall_ns: t.u64("wall_ns", i),
            ggc_bytes: t.u64("ggc_bytes", i),
        })
        .collect();

    let f = Rows::of(
        db,
        &format!(
            "select name, own_ns, units, file from function_cost order by own_ns desc, name limit {top}"
        ),
    )?;
    let functions = (0..f.len())
        .map(|i| FunctionFact {
            name: f.text("name", i),
            itself_ns: f.u64("own_ns", i),
            units: f.u64("units", i) as u32,
            file: f.text_opt("file", i),
        })
        .collect();

    let t = Rows::of(
        db,
        &format!(
            "select name, own_est_ns, est_ns, samples, passes_ns, units, instances, file from template_cost \
             where samples >= 30 order by own_est_ns + passes_ns desc, name limit {top}"
        ),
    )?;
    let templates = (0..t.len())
        .map(|i| TemplateFact {
            name: t.text("name", i),
            ns: t.u64("est_ns", i),
            own_ns: t.u64("own_est_ns", i),
            samples: t.u64("samples", i),
            back_ns: t.u64("passes_ns", i),
            units: t.u64("units", i) as u32,
            instances: t.u64("instances", i) as u32,
            file: t.text_opt("file", i),
        })
        .collect();

    let h = Rows::of(
        db,
        &format!(
            "select path, front_ns, est_ns, est_samples, passes_ns, units, bytes from header_cost \
             order by front_ns + passes_ns desc, path limit {top}"
        ),
    )?;
    let headers = (0..h.len())
        .map(|i| HeaderFact {
            path: h.text("path", i),
            units: h.u64("units", i) as usize,
            itself: Time {
                ns: h.u64("front_ns", i),
                estimated_ns: h.u64("est_ns", i),
                samples: h.u64("est_samples", i),
            },
            back_ns: h.u64("passes_ns", i),
            bytes: h.int_opt("bytes", i).map(|b| b as u64),
        })
        .collect();

    let s = Rows::of(db, "select ns from in_several")?;
    let d = Rows::of(db, "select * from data_health")?;
    let changed = Rows::of(db, "select display from changed_files order by display")?;
    let m = Rows::of(
        db,
        "select version, target, reason from unmeasured_compilers",
    )?;
    let ccache = Rows::of(db, "select ccache from build")?;
    Ok(Data {
        scope,
        exit,
        build,
        units,
        phases,
        passes,
        compilers,
        timevars,
        timevar_units: d.u64("timevar_runs", 0) as usize,
        unread_timevars: d.u64("unread_timevars", 0) as usize,
        in_several_ns: s.u64("ns", 0),
        functions,
        templates,
        headers,
        unmeasured_compilers: (0..m.len())
            .map(|i| UnmeasuredCompiler {
                version: m.text("version", i),
                target: m.text("target", i),
                reason: m.text("reason", i),
            })
            .collect(),
        ccache: ccache.boolean("ccache", 0),
        precompiled: b.u64("precompiled", 0) as usize,
        others: LeftOut {
            runs: b.u64("other_runs", 0) as usize,
            wall_ns: b.u64("other_ns", 0),
        },
        checks: LeftOut {
            runs: b.u64("check_runs", 0) as usize,
            wall_ns: b.u64("check_ns", 0),
        },
        unreadable_records: b.u64("unreadable_records", 0) as usize,
        health: Health {
            untimed_bodies: d.u64("untimed_bodies", 0),
            untimed_ns: d.u64("untimed_ns", 0),
            pass_mismatch_units: d.u64("pass_mismatch_runs", 0) as usize,
            own_ns: d.u64("own_ns", 0),
            changed_files: (0..changed.len())
                .map(|i| changed.text("display", i))
                .collect(),
        },
    })
}

/// Fails when no unit is in the scope; tells of its paths that have no
/// source in the build.
pub fn check_scope(db: &Db, scope: &crate::scope::Scope) -> Result<()> {
    let Some(named) = scope.named() else {
        return Ok(());
    };
    let s = Rows::of(
        db,
        "select f.path from runs r join files f on f.file = r.source",
    )?;
    let sources: Vec<std::path::PathBuf> = (0..s.len()).map(|i| s.text("path", i).into()).collect();
    let units = Rows::of(db, "select count(*) as n from scope_units")?;
    if units.u64("n", 0) == 0 && !sources.is_empty() {
        anyhow::bail!("no compiled source is in {named} (gnumonic sources tells where they are)");
    }
    for path in scope.without(&sources) {
        eprintln!("gnumonic: no compiled source is in {}", path.display());
    }
    Ok(())
}

/// A query's rows, read by column name.
struct Rows(RecordBatch);

impl Rows {
    fn of(db: &Db, sql: &str) -> Result<Rows> {
        let batches = db.sql(sql).with_context(|| format!("in {sql}"))?;
        let schema = match batches.first() {
            Some(b) => b.schema(),
            None => db.schema_of(sql)?,
        };
        Ok(Rows(concat_batches(&schema, &batches)?))
    }

    fn len(&self) -> usize {
        self.0.num_rows()
    }

    fn column(&self, name: &str, to: &DataType) -> std::sync::Arc<dyn Array> {
        let column = self
            .0
            .column_by_name(name)
            .unwrap_or_else(|| panic!("no column {name}"));
        cast(column, to).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn int_opt(&self, name: &str, row: usize) -> Option<i64> {
        let c = self.column(name, &DataType::Int64);
        (row < c.len() && c.is_valid(row)).then(|| c.as_primitive::<Int64Type>().value(row))
    }

    fn u64(&self, name: &str, row: usize) -> u64 {
        self.int_opt(name, row).unwrap_or(0).max(0) as u64
    }

    fn float(&self, name: &str, row: usize) -> f64 {
        let c = self.column(name, &DataType::Float64);
        match row < c.len() && c.is_valid(row) {
            true => c.as_primitive::<Float64Type>().value(row),
            false => 0.0,
        }
    }

    fn boolean(&self, name: &str, row: usize) -> bool {
        let c = self.column(name, &DataType::Boolean);
        row < c.len() && c.is_valid(row) && c.as_boolean().value(row)
    }

    fn text_opt(&self, name: &str, row: usize) -> Option<String> {
        let c = self.column(name, &DataType::Utf8);
        (row < c.len() && c.is_valid(row)).then(|| c.as_string::<i32>().value(row).to_owned())
    }

    fn text(&self, name: &str, row: usize) -> String {
        self.text_opt(name, row).unwrap_or_default()
    }
}
