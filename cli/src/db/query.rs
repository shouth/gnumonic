// SPDX-License-Identifier: Apache-2.0
//
// Queries of a session's database: its tables, the scope of the report as
// tables of their own (scope_paths, scope_settings), and the views of
// views.sql over them.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use datafusion::arrow::array::{AsArray, RecordBatch};
use datafusion::execution::context::SessionContext;
use datafusion::prelude::{ParquetReadOptions, SessionConfig};

use super::table::doc;
use crate::scope::Scope;

/// The views, which say what the numbers of the reports are.
pub const VIEWS: &str = include_str!("views.sql");

/// The queries of the HTML report's pages, by name: what each page shows,
/// with the parameters (`$name`) that tell of which unit, function... it is.
pub const QUERIES: &str = include_str!("queries.sql");

/// The queries the server shapes lists, trees and the include map from, by
/// name; not the pages'.
pub const SHAPES: &str = include_str!("shapes.sql");

/// A query's result: its schema, also when it has no rows.
pub struct Rows {
    pub schema: datafusion::arrow::datatypes::SchemaRef,
    pub batches: Vec<RecordBatch>,
}

impl Rows {
    async fn of(df: datafusion::dataframe::DataFrame) -> datafusion::error::Result<Rows> {
        let schema = std::sync::Arc::new(df.schema().as_arrow().clone());
        Ok(Rows {
            schema,
            batches: df.collect().await?,
        })
    }
}

pub struct Db {
    ctx: SessionContext,
    runtime: tokio::runtime::Runtime,
    /// The trees of compile time, and what they are made of.
    flames: std::sync::Arc<super::flame::Flames>,
}

impl Db {
    /// The database of the session at `session`, of what `scope` is of.
    pub fn open(session: &Path, scope: &Scope, configure_checks: bool) -> Result<Db> {
        let dir = super::ensure(session)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .build()
            .context("cannot start the query engine")?;
        let config = SessionConfig::new().with_information_schema(true);
        let db = Db {
            ctx: SessionContext::new_with_config(config),
            runtime,
            flames: Default::default(),
        };
        for table in super::tables::ALL {
            let path = dir.join(format!("{}.parquet", table.name));
            let path = path
                .to_str()
                .context("the session's path is not UTF-8")?
                .to_owned();
            db.block(
                db.ctx
                    .register_parquet(table.name, &path, ParquetReadOptions::default()),
            )
            .with_context(|| format!("cannot read {path}"))?;
        }
        db.register_scope(scope, configure_checks)?;
        // The trees built here: flame_tree(run, below, depth, least), and
        // what their kinds of nodes are.
        for (name, of) in [
            ("flame_tree", super::flame::Of::Compile),
            ("request_tree", super::flame::Of::Requests),
        ] {
            db.ctx.register_udtf(
                name,
                std::sync::Arc::new(super::flame::FlameTree {
                    flames: std::sync::Arc::clone(&db.flames),
                    of,
                }),
            );
        }
        db.ctx
            .register_batch("tree_what", super::flame::what_table()?)?;
        for (name, sql) in views(VIEWS) {
            db.block(async { db.ctx.sql(&sql).await?.collect().await })
                .with_context(|| format!("in the view {name}"))?;
        }
        Ok(db)
    }

    /// What is written in files, left out: queries then tell no line's text.
    pub fn without_source_text(&self) -> Result<()> {
        use datafusion::datasource::MemTable;
        use std::sync::Arc;
        let df = self.block(self.ctx.table("source_lines"))?;
        let schema = Arc::new(datafusion::arrow::datatypes::Schema::new(
            df.schema()
                .as_arrow()
                .fields()
                .iter()
                .map(|f| {
                    datafusion::arrow::datatypes::Field::new(f.name(), f.data_type().clone(), true)
                })
                .collect::<Vec<_>>(),
        ));
        self.ctx.deregister_table("source_lines")?;
        self.ctx.register_table(
            "source_lines",
            Arc::new(MemTable::try_new(schema, vec![vec![]])?),
        )?;
        Ok(())
    }

    /// Views computed once and kept as tables, for many questions of them;
    /// in the order given, each of those before it as kept.
    pub fn materialize(&self, views: &[&str]) -> Result<()> {
        use datafusion::arrow::datatypes::{Field, Schema};
        use datafusion::datasource::MemTable;
        use std::sync::Arc;
        for &name in views {
            let df = self.block(self.ctx.table(name))?;
            let schema = df.schema().as_arrow().clone();
            let batches = self.block(df.collect())?;
            let plain = Arc::new(Schema::new(
                schema
                    .fields()
                    .iter()
                    .map(|f| Field::new(f.name(), f.data_type().clone(), true))
                    .collect::<Vec<_>>(),
            ));
            let batches = batches
                .into_iter()
                .map(|b| RecordBatch::try_new(plain.clone(), b.columns().to_vec()))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            // Spread over partitions, for a question to read them at once.
            let parts = std::thread::available_parallelism().map_or(1, |n| n.get());
            let mut split: Vec<Vec<RecordBatch>> = vec![Vec::new(); parts];
            for (i, b) in batches.into_iter().enumerate() {
                split[i % parts].push(b);
            }
            self.ctx.deregister_table(name)?;
            self.ctx
                .register_table(name, Arc::new(MemTable::try_new(plain, split)?))
                .with_context(|| format!("cannot keep {name}"))?;
        }
        Ok(())
    }

    /// A tree of compile time (see flame.rs).
    pub fn flame(&self, ask: &super::flame::Ask) -> Result<Vec<super::flame::Node>> {
        self.block(self.flames.tree(&self.ctx, ask))
    }

    fn block<F: std::future::Future>(&self, f: F) -> F::Output {
        self.runtime.block_on(f)
    }

    /// The schema of a query's result.
    pub fn schema_of(&self, sql: &str) -> Result<datafusion::arrow::datatypes::SchemaRef> {
        let df = self.block(self.ctx.sql(sql))?;
        Ok(std::sync::Arc::new(df.schema().as_arrow().clone()))
    }

    /// A named query of the pages' (QUERIES), with its parameters as text.
    pub fn named(&self, name: &str, params: &[(String, String)]) -> Result<Rows> {
        let Some((_, sql)) = named_queries().into_iter().find(|(n, _)| n == name) else {
            bail!("no query {name}");
        };
        self.with_params(&sql, params)
    }

    /// A named query of SHAPES, or of the pages', with its parameters.
    pub fn shaped(&self, name: &str, params: &[(String, String)]) -> Result<Rows> {
        self.with_params(&any_query(name)?, params)
    }

    fn with_params(&self, sql: &str, params: &[(String, String)]) -> Result<Rows> {
        use datafusion::common::ParamValues;
        use datafusion::scalar::ScalarValue;
        let values: std::collections::HashMap<String, ScalarValue> = params
            .iter()
            .map(|(k, v)| (k.clone(), ScalarValue::Utf8(Some(v.clone()))))
            .collect();
        Ok(self.block(async {
            let df = self.ctx.sql(sql).await?;
            let df = match values.is_empty() {
                true => df,
                false => df.with_param_values(ParamValues::Map(
                    values.into_iter().map(|(k, v)| (k, v.into())).collect(),
                ))?,
            };
            Rows::of(df).await
        })?)
    }

    pub fn sql(&self, sql: &str) -> Result<Vec<RecordBatch>> {
        Ok(self.block(async { self.ctx.sql(sql).await?.collect().await })?)
    }

    /// The scope as tables: its paths, and what the project is.
    fn register_scope(&self, scope: &Scope, configure_checks: bool) -> Result<()> {
        use datafusion::arrow::array::{BooleanArray, StringArray};
        use datafusion::arrow::datatypes::{DataType, Field, Schema};
        use std::sync::Arc;

        let prefixes = scope.prefixes();
        let paths = RecordBatch::try_new(
            Arc::new(Schema::new(vec![
                Field::new("path", DataType::Utf8, false),
                Field::new("exclude", DataType::Boolean, false),
            ])),
            vec![
                Arc::new(StringArray::from_iter_values(
                    prefixes.iter().map(|(p, _)| p.display().to_string()),
                )),
                Arc::new(BooleanArray::from(
                    prefixes.iter().map(|(_, e)| *e).collect::<Vec<_>>(),
                )),
            ],
        )?;
        self.ctx.register_batch("scope_paths", paths)?;

        // The project's directory, which paths are shown relative to.
        let sources = self.sql(
            "select f.path from runs r join files f on f.file = r.source where r.kind = 'unit'",
        )?;
        let sources: Vec<PathBuf> = sources
            .iter()
            .flat_map(|b| {
                let column =
                    datafusion::arrow::compute::cast(b.column(0), &DataType::Utf8).unwrap();
                column
                    .as_string::<i32>()
                    .iter()
                    .flatten()
                    .map(PathBuf::from)
                    .collect::<Vec<_>>()
            })
            .filter(|p| scope.contains(p))
            .collect();
        let root = match scope.has_paths() {
            true => scope.dir(&sources),
            false => crate::paths::sources_root(sources.iter().map(PathBuf::as_path)),
        };
        let root = match root {
            Some(root) => root,
            None => {
                let cwd = self.sql("select cwd from build")?;
                let column = datafusion::arrow::compute::cast(cwd[0].column(0), &DataType::Utf8)?;
                PathBuf::from(column.as_string::<i32>().value(0))
            }
        };
        let settings = RecordBatch::try_new(
            Arc::new(Schema::new(vec![
                Field::new("project_root", DataType::Utf8, false),
                Field::new("everything", DataType::Boolean, false),
                Field::new("has_paths", DataType::Boolean, false),
                Field::new("configure_checks", DataType::Boolean, false),
            ])),
            vec![
                Arc::new(StringArray::from(vec![root.display().to_string()])),
                Arc::new(BooleanArray::from(vec![scope.is_everything()])),
                Arc::new(BooleanArray::from(vec![scope.has_paths()])),
                Arc::new(BooleanArray::from(vec![configure_checks])),
            ],
        )?;
        self.ctx.register_batch("scope_settings", settings)?;
        Ok(())
    }
}

/// The views of a file of them: each `create view <name>` statement, with
/// the comment lines above it, which say what it is.
pub fn views(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for statement in text.split(";\n") {
        let sql = statement.trim();
        let body: String = sql
            .lines()
            .filter(|l| !l.trim_start().starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n");
        let words: Vec<&str> = body.split_whitespace().take(3).collect();
        if let ["create", "view", name] = words.as_slice() {
            // From the comment right above it: not what is above that (the
            // file's own, before the first view).
            let lines: Vec<&str> = sql.lines().collect();
            let at = lines
                .iter()
                .position(|l| !l.trim_start().starts_with("--") && !l.trim().is_empty())
                .unwrap_or(0);
            let start = lines[..at]
                .iter()
                .rposition(|l| l.trim().is_empty())
                .map_or(0, |i| i + 1);
            out.push((name.to_string(), lines[start..].join("\n")));
        }
    }
    out
}

/// The named queries: each after a line `-- name: <name>`, with the comment
/// lines after that, which say what it is.
pub fn named_queries() -> Vec<(String, String)> {
    queries_of(QUERIES)
}

/// A named query of SHAPES or of the pages'.
pub fn any_query(name: &str) -> Result<String> {
    queries_of(SHAPES)
        .into_iter()
        .chain(named_queries())
        .find(|(n, _)| n == name)
        .map(|(_, sql)| sql)
        .with_context(|| format!("no query {name}"))
}

fn queries_of(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.trim().strip_prefix("-- name:") {
            out.push((name.trim().to_owned(), String::new()));
        } else if let Some((_, sql)) = out.last_mut() {
            sql.push_str(line);
            sql.push('\n');
        }
    }
    for (_, sql) in &mut out {
        *sql = sql.trim().trim_end_matches(';').to_owned();
    }
    out
}

/// A query's answer as JSON, as gnumonic serve answers and a report in one
/// file has it: its columns, and its rows as objects, with null where a
/// value is.
pub fn json(rows: &Rows) -> Result<Vec<u8>> {
    use datafusion::arrow::datatypes::{DataType, Field, Schema};
    use datafusion::arrow::json::{WriterBuilder, writer::JsonArray};
    use std::sync::Arc;
    // Text as Utf8, which JSON writes.
    fn plain(t: &DataType) -> DataType {
        match t {
            DataType::Utf8View | DataType::LargeUtf8 => DataType::Utf8,
            DataType::List(f) | DataType::LargeList(f) | DataType::ListView(f) => {
                DataType::List(Arc::new(Field::new(f.name(), plain(f.data_type()), true)))
            }
            t => t.clone(),
        }
    }
    let schema = Arc::new(Schema::new(
        rows.schema
            .fields()
            .iter()
            .map(|f| Field::new(f.name(), plain(f.data_type()), true))
            .collect::<Vec<_>>(),
    ));
    let mut out = br#"{"columns":"#.to_vec();
    serde_json::to_writer(
        &mut out,
        &schema
            .fields()
            .iter()
            .map(|f| f.name().as_str())
            .collect::<Vec<_>>(),
    )?;
    out.extend_from_slice(br#","rows":"#);
    let mut body = Vec::new();
    {
        let mut writer = WriterBuilder::new()
            .with_explicit_nulls(true)
            .build::<_, JsonArray>(&mut body);
        for b in &rows.batches {
            let columns = b
                .columns()
                .iter()
                .zip(schema.fields())
                .map(|(c, f)| datafusion::arrow::compute::cast(c, f.data_type()))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            writer.write(&RecordBatch::try_new(schema.clone(), columns)?)?;
        }
        writer.finish()?;
    }
    if body.is_empty() {
        body.extend_from_slice(b"[]");
    }
    out.extend_from_slice(&body);
    out.push(b'}');
    Ok(out)
}

/// What a view is, from the comment lines above it.
pub fn view_doc(sql: &str) -> String {
    let lines: Vec<&str> = sql
        .lines()
        .take_while(|l| l.trim_start().starts_with("--"))
        .map(|l| l.trim_start().trim_start_matches("--"))
        .collect();
    doc(&lines)
}

/// How query results are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// A table to read.
    Table,
    Csv,
    /// One JSON object per row, a line each.
    Json,
}

pub fn write(batches: &[RecordBatch], format: Format, out: &mut dyn std::io::Write) -> Result<()> {
    match format {
        Format::Table => {
            let table = datafusion::arrow::util::pretty::pretty_format_batches(batches)?;
            writeln!(out, "{table}")?;
        }
        Format::Csv => {
            let mut writer = datafusion::arrow::csv::Writer::new(out);
            for b in batches {
                writer.write(b)?;
            }
        }
        Format::Json => {
            let mut writer = datafusion::arrow::json::LineDelimitedWriter::new(out);
            for b in batches {
                writer.write(b)?;
            }
            writer.finish()?;
        }
    }
    Ok(())
}

/// `gnumonic query`.
pub fn run(session: &Path, scope: &Scope, sql: &str, format: Format) -> Result<()> {
    let sql = match sql {
        "-" => std::io::read_to_string(std::io::stdin()).context("cannot read the query")?,
        sql => sql.to_owned(),
    };
    if sql.trim().is_empty() {
        bail!("no query");
    }
    let db = Db::open(session, scope, false)?;
    let batches = db.sql(&sql)?;
    write(&batches, format, &mut std::io::stdout().lock())
}

/// `gnumonic schema`: the tables and views, with what they and their columns are.
pub fn describe() -> String {
    use std::fmt::Write;
    let mut out = String::new();
    // The rules at the top of tables.rs.
    for line in include_str!("tables.rs").lines().skip(2) {
        let Some(text) = line.strip_prefix("//") else {
            break;
        };
        let _ = writeln!(out, "{}", text.strip_prefix(' ').unwrap_or(text));
    }
    out.push('\n');
    let _ = writeln!(out, "TABLES\n");
    for table in super::tables::ALL {
        let schema = (table.schema)();
        let _ = writeln!(
            out,
            "{}: {}",
            table.name,
            table.doc.split_whitespace().collect::<Vec<_>>().join(" ")
        );
        for f in schema.fields() {
            let doc = f
                .metadata()
                .get(super::table::DESCRIPTION)
                .map_or("", String::as_str);
            let null = if f.is_nullable() { ", null" } else { "" };
            let _ = writeln!(
                out,
                "  {} ({}{null}){}",
                f.name(),
                type_name(f.data_type()),
                match doc {
                    "" => String::new(),
                    doc => format!(": {doc}"),
                }
            );
        }
        out.push('\n');
    }
    let _ = writeln!(
        out,
        "SCOPE\n\nscope_paths (path, exclude) and scope_settings (project_root, everything, has_paths, configure_checks): what `gnumonic query PATH... --exclude PATH` is of.\n"
    );
    let _ = writeln!(
        out,
        "TREES\n\nflame_tree(run, below, depth, least): the compile time as a tree, as the report's flame chart has it: the phases; in the front end and optimization the files the time is caused in, their functions and lines, and what a line requests; the passes; what a run read by #include. One row a node (id, parent, ord, label, kind, what, ns with what is below it, est_ns and samples of it estimated, units, file, function, line, template, pass, gloss, code, name, in_order, more, count), depth first. run: '' all, or a run. below: a node's id ('' the root). depth: levels below it, null all. least: below the first level, no item (file, function, line, instance, pass, header) smaller than this part of the node, 0 all; what is left out is one node of kind 'omitted' under its parent, with how many it is (count). request_tree(below, depth, least): the chains of requests over all the report's runs, as flame_tree: what a function, a template's instances or a line request first, and all those request in turn, the same instance under the same one together; below starts with its root, 'function:<id>', 'template:<id>' or 'line:<file>:<line>'; front_ns and back_ns of each. tree_what (what, title): what each kind of node is.\n"
    );
    let _ = writeln!(out, "VIEWS\n");
    for (name, sql) in views(VIEWS) {
        let _ = writeln!(out, "{name}: {}", view_doc(&sql));
    }
    out
}

fn type_name(t: &datafusion::arrow::datatypes::DataType) -> String {
    use datafusion::arrow::datatypes::DataType::*;
    match t {
        Int64 | Int32 => "integer".into(),
        Float64 => "double".into(),
        Boolean => "boolean".into(),
        Utf8 => "text".into(),
        List(_) => "list of text".into(),
        other => other.to_string(),
    }
}
