// SPDX-License-Identifier: Apache-2.0
//
// Queries of a session's database: its tables, the scope of the report as
// tables of their own (scope_paths, scope_settings), the views of views.sql
// over them, which are what can be asked, and what the reports are made of
// (report/).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use datafusion::arrow::array::{AsArray, RecordBatch};
use datafusion::execution::context::SessionContext;
use datafusion::prelude::{ParquetReadOptions, SessionConfig};

use super::table::doc;
use crate::scope::Scope;

/// The views, which say what the numbers of the reports are.
pub const VIEWS: &str = include_str!("views.sql");

/// The views the reports are made of, over those: not told of.
const PARTS: &str = include_str!("report/views.sql");

/// The queries of the HTML report's pages, by name: what each page shows,
/// with the parameters (`$name`) that tell of which unit, function... it is.
pub const QUERIES: &str = include_str!("report/queries.sql");

/// The queries the server shapes lists, trees and the include map from, by
/// name; not the pages'.
pub const SHAPES: &str = include_str!("report/shapes.sql");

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
    flames: super::flame::Flames,
}

impl Db {
    /// The database of the session at `session`, of what `scope` is of.
    pub fn open(session: &Path, scope: &Scope, configure_checks: bool) -> Result<Db> {
        let dir = super::ensure(session)?;
        let db = Db::new()?;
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
        db.make_views()?;
        Ok(db)
    }

    /// Of no session: the tables empty, the scope everything; for what the
    /// views are, as planned.
    pub fn empty() -> Result<Db> {
        use datafusion::datasource::MemTable;
        let db = Db::new()?;
        for table in super::tables::ALL {
            let empty = MemTable::try_new((table.schema)(), vec![vec![]])?;
            db.ctx
                .register_table(table.name, std::sync::Arc::new(empty))?;
        }
        db.register_scope(&Scope::new(Path::new("/"), &[], &[])?, false)?;
        db.make_views()?;
        Ok(db)
    }

    fn new() -> Result<Db> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .build()
            .context("cannot start the query engine")?;
        // information_schema tells the tables, views and their columns.
        let config = SessionConfig::new().with_information_schema(true);
        Ok(Db {
            ctx: SessionContext::new_with_config(config),
            runtime,
            flames: Default::default(),
        })
    }

    fn make_views(&self) -> Result<()> {
        // The reports' parts are views of a schema of their own: told apart
        // from what one asks of (information_schema has them as `report`).
        self.block(async { self.ctx.sql("create schema report").await?.collect().await })?;
        for (name, sql) in all_views() {
            self.block(async { self.ctx.sql(&sql).await?.collect().await })
                .with_context(|| format!("in the view {name}"))?;
        }
        Ok(())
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
    pub fn materialize(&self, names: &[&str]) -> Result<()> {
        use datafusion::arrow::datatypes::{Field, Schema};
        use datafusion::datasource::MemTable;
        use std::sync::Arc;
        let mut kept: Vec<&str> = Vec::new();
        for &name in names {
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
            kept.push(name);
            // A view holds the plan it was made with: made again, those over
            // this one read it as kept.
            for (view, sql) in all_views() {
                if kept.contains(&view.as_str()) {
                    continue;
                }
                let sql = sql.replacen("create view", "create or replace view", 1);
                self.block(async { self.ctx.sql(&sql).await?.collect().await })
                    .with_context(|| format!("in the view {view}"))?;
            }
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
        let params: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let values = param_values(&params)?;
        Ok(self.block(async {
            let df = self.ctx.sql(sql).await?;
            let df = match params.is_empty() {
                true => df,
                false => df.with_param_values(values)?,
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
                Field::new("excepted", DataType::Boolean, false),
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
            "select f.path from units r join files f on f.file = r.source where r.kind = 'build'",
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
                // Where the build ran; of no build (Db::empty), the root.
                let cwd = self.sql("select cwd from build")?;
                match cwd.iter().find(|b| b.num_rows() > 0) {
                    Some(b) => {
                        let column =
                            datafusion::arrow::compute::cast(b.column(0), &DataType::Utf8)?;
                        PathBuf::from(column.as_string::<i32>().value(0))
                    }
                    None => PathBuf::from("/"),
                }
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

/// The parameters of a query as their columns are typed: ids (file,
/// function, template, pass) are 64-bit, a line and a unit 32-bit; a unit of ''
/// is none (all of the report's), as `$unit is null` asks.
pub fn param_values(params: &[(&str, &str)]) -> Result<datafusion::common::ParamValues> {
    use datafusion::scalar::ScalarValue;
    let value = |name: &str, v: &str| -> Result<ScalarValue> {
        let bad = || anyhow::anyhow!("{name} is not a number: {v}");
        Ok(match name {
            "file" | "function" | "template" | "pass" => {
                ScalarValue::Int64(Some(v.parse().map_err(|_| bad())?))
            }
            "line" => ScalarValue::Int32(Some(v.parse().map_err(|_| bad())?)),
            "unit" if v.is_empty() => ScalarValue::Int32(None),
            "unit" => ScalarValue::Int32(Some(v.parse().map_err(|_| bad())?)),
            _ => ScalarValue::Utf8(Some(v.to_owned())),
        })
    };
    Ok(datafusion::common::ParamValues::Map(
        params
            .iter()
            .map(|&(k, v)| Ok((k.to_owned(), value(k, v)?.into())))
            .collect::<Result<_>>()?,
    ))
}

/// The views of a file of them: each `create view <name>` statement, with
/// the comment lines above it, which say what it is.
pub fn views(text: &str) -> Vec<(String, String)> {
    // A statement ends at a line of SQL that ends with ';': not at one in
    // the comments.
    let mut statements = Vec::new();
    let mut at = String::new();
    for line in text.lines() {
        at.push_str(line);
        at.push('\n');
        if code_of(line).trim_end().ends_with(';') {
            statements.push(std::mem::take(&mut at));
        }
    }
    statements.push(at);
    let mut out = Vec::new();
    for statement in &statements {
        let sql = statement.trim().trim_end_matches(';');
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

/// The views of VIEWS and PARTS, each after those it reads: the reports'
/// parts read the views one asks of, and these may read parts.
fn all_views() -> Vec<(String, String)> {
    let all: Vec<(String, String)> = views(VIEWS).into_iter().chain(views(PARTS)).collect();
    let reads = |sql: &str, name: &str| {
        sql.lines()
            .map(code_of)
            .flat_map(|l| l.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')))
            .any(|word| word == name)
    };
    fn visit(
        i: usize,
        all: &[(String, String)],
        reads: &dyn Fn(&str, &str) -> bool,
        state: &mut [u8],
        out: &mut Vec<usize>,
    ) {
        if state[i] != 0 {
            return;
        }
        state[i] = 1;
        for (j, (name, _)) in all.iter().enumerate() {
            if j != i && reads(&all[i].1, name) {
                visit(j, all, reads, state, out);
            }
        }
        state[i] = 2;
        out.push(i);
    }
    let mut state = vec![0; all.len()];
    let mut order = Vec::new();
    for i in 0..all.len() {
        visit(i, &all, &reads, &mut state, &mut order);
    }
    order.into_iter().map(|i| all[i].clone()).collect()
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
/// A line of SQL without its comment.
fn code_of(line: &str) -> &str {
    line.find("--").map_or(line, |at| &line[..at])
}

/// What a view's columns are: the comment at the end of the line that ends
/// with a column (`... as name, -- What it is.`), and the comment lines right
/// below it that start where it starts.
pub fn column_docs(sql: &str) -> std::collections::HashMap<String, String> {
    let mut out: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    // The column of the last line of code, and where its comment starts.
    let mut at: Option<(String, Option<usize>)> = None;
    for line in sql.lines() {
        let code = code_of(line).trim();
        let comment = line
            .find("--")
            .map(|start| (start, line[start + 2..].trim()));
        if code.is_empty() {
            // A comment line: the comment of the line above, or more of it
            // when it starts where that does.
            match (&mut at, comment) {
                (Some((name, start @ None)), Some((column, text))) => {
                    out.insert(name.clone(), text.to_owned());
                    *start = Some(column);
                }
                (Some((name, Some(start))), Some((column, text))) if *start == column => {
                    let doc = out.entry(name.clone()).or_default();
                    doc.push(' ');
                    doc.push_str(text);
                }
                _ => at = None,
            }
            continue;
        }
        let name = code
            .trim_end_matches([',', ';'])
            .split_whitespace()
            .last()
            .map(|w| w.rsplit('.').next().unwrap_or(w).to_owned());
        at = name.map(|name| {
            let start = comment.map(|(column, text)| {
                out.insert(name.clone(), text.to_owned());
                column
            });
            (name, start)
        });
    }
    out
}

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

/// `gnumonic schema`: the views and tables, with what they and their columns
/// are; of only those named, when names are given.
pub fn describe(names: &[String]) -> Result<String> {
    use std::fmt::Write;
    let db = Db::empty()?;
    let views = views(VIEWS);
    let tables = super::tables::ALL;
    for name in names {
        if !views.iter().any(|(v, _)| v == name) && !tables.iter().any(|t| t.name == name) {
            bail!("no view or table {name} (see `gnumonic schema`)");
        }
    }
    let wanted = |name: &str| names.is_empty() || names.iter().any(|n| n == name);
    let column = |out: &mut String, f: &datafusion::arrow::datatypes::Field, doc: &str| {
        let null = if f.is_nullable() { ", null" } else { "" };
        let doc = match doc {
            "" => String::new(),
            doc => format!(": {doc}"),
        };
        let _ = writeln!(
            out,
            "  {} ({}{null}){doc}",
            f.name(),
            type_name(f.data_type())
        );
    };
    let mut out = String::new();
    // The comment at the top of a file, but its first two lines (the license).
    let preamble = |out: &mut String, text: &str, prefix: &str| {
        for line in text.lines().skip(2) {
            let Some(text) = line.strip_prefix(prefix) else {
                break;
            };
            let _ = writeln!(out, "{}", text.strip_prefix(' ').unwrap_or(text));
        }
        out.push('\n');
    };
    if names.is_empty() {
        let _ = writeln!(out, "VIEWS\n");
        preamble(&mut out, VIEWS, "--");
    }
    for (name, sql) in &views {
        if !wanted(name) {
            continue;
        }
        let _ = writeln!(out, "{name}: {}", view_doc(sql));
        let docs = column_docs(sql);
        let schema = db.schema_of(&format!("select * from {name}"))?;
        for f in schema.fields() {
            column(&mut out, f, docs.get(f.name()).map_or("", String::as_str));
        }
        out.push('\n');
    }
    if names.is_empty() {
        let _ = writeln!(
            out,
            "SCOPE\n\n\
             The tables scope_paths (path, excepted) and scope_settings (project_root, everything, \
             has_paths, configure_checks) hold the --scope and --except paths of this run of \
             gnumonic. They are not part of the session's data. The views above use them to \
             select the units in scope.\n\n\
             information_schema.tables and information_schema.columns list the same views and \
             tables. Views in the schema `report` are internal to gnumonic's reports.\n"
        );
        let _ = writeln!(out, "TABLES\n");
        preamble(&mut out, include_str!("tables.rs"), "//");
    }
    let table = |out: &mut String, table: &super::table::TableDoc| {
        let schema = (table.schema)();
        let doc = table.doc.split_whitespace().collect::<Vec<_>>().join(" ");
        let _ = writeln!(out, "{}: {doc}", table.name);
        for f in schema.fields() {
            let doc = f
                .metadata()
                .get(super::table::DESCRIPTION)
                .map_or("", String::as_str);
            column(out, f, doc);
        }
        out.push('\n');
    };
    for t in tables {
        if !super::tables::INDEXES.contains(&t.name) && wanted(t.name) {
            table(&mut out, t);
        }
    }
    if names.is_empty() {
        let _ = writeln!(
            out,
            "INDEXES\n\n\
             Tables derived from the tables above, to make questions about what is above or \
             below a node in a tree a join. They hold no measurements.\n"
        );
    }
    for t in tables {
        if super::tables::INDEXES.contains(&t.name) && wanted(t.name) {
            table(&mut out, t);
        }
    }
    Ok(out)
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

#[cfg(test)]
mod tests {
    use super::*;
    use datafusion::common::ParamValues;
    use datafusion::scalar::ScalarValue;

    #[test]
    fn a_semicolon_in_a_comment_ends_no_view() {
        let text = "-- The file's own.\n\ncreate view a as select 1 as x;\n\n-- Of b; the rest of it,\n-- and more;\ncreate view b as\nselect 2 as y;\n";
        let got = views(text);
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].0, "b");
        assert_eq!(view_doc(&got[1].1), "Of b; the rest of it, and more;");
    }

    #[test]
    fn columns_are_told_by_the_comments_at_their_ends() {
        let sql = "create view v as\nselect a.x,            -- The x.\n       a.y + 1 as y,     -- The y,\n                         -- and more.\n       z                 -- The z.\n  -- Not of z: starts elsewhere.\nfrom a;";
        let docs = column_docs(sql);
        assert_eq!(docs["x"], "The x.");
        assert_eq!(docs["y"], "The y, and more.");
        assert_eq!(docs["z"], "The z.");
        let sql =
            "select count(*) as n,\n                    -- How many.\n  max(a) as m; -- The most.";
        let docs = column_docs(sql);
        assert_eq!(docs["n"], "How many.");
        assert_eq!(docs["m"], "The most.");
        assert_eq!(
            views("create view v as select 1 as m; -- The most.\n").len(),
            1
        );
    }

    #[test]
    fn parameters_are_typed_as_their_columns() {
        let ParamValues::Map(values) = param_values(&[
            ("file", "-12"),
            ("line", "3"),
            ("unit", ""),
            ("way", "into"),
        ])
        .unwrap() else {
            panic!("not by name");
        };
        assert_eq!(values["file"].value(), &ScalarValue::Int64(Some(-12)));
        assert_eq!(values["line"].value(), &ScalarValue::Int32(Some(3)));
        assert_eq!(values["unit"].value(), &ScalarValue::Int32(None));
        assert_eq!(
            values["way"].value(),
            &ScalarValue::Utf8(Some("into".into()))
        );
        assert!(param_values(&[("function", "f")]).is_err());
    }
}
