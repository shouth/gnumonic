// SPDX-License-Identifier: Apache-2.0
//
// The compile time as a tree, as the flame chart and the bars show it: the
// phases; in the front end and optimization, the files the time is caused
// in, the functions in them and their lines, and the way from a line to
// what it requests; the passes; and what a run read by #include.
//
// A tree is asked for below one of its nodes (`below`, by its id), to a
// depth, and without what is smaller than a part of that node (`least`):
// SQL as `flame_tree(run, below, depth, least)`, gnumonic serve as
// /api/tree/compile. Each node's id says where it is, and is what is asked
// below it. What each kind of node is (`what`) is told in `tree_what`.
//
// So are the chains of requests (`request_tree(below, depth, least)`,
// /api/tree/requests): what a function, a template's instances or a line
// request, and what those request in turn, over all the report's runs; the
// same instance under the same one together. Its root is in `below`:
// 'function:<id>', 'template:<id>' or 'line:<file>:<line>'.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, BooleanArray, BooleanBuilder, Int64Array, Int64Builder, RecordBatch,
    StringArray, StringBuilder, UInt32Builder,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, Int64Type, Schema, SchemaRef};
use datafusion::catalog::{Session, TableFunctionArgs, TableFunctionImpl, TableProvider};
use datafusion::datasource::{MemTable, TableType};
use datafusion::error::DataFusionError;
use datafusion::execution::context::{SessionContext, SessionState};
use datafusion::logical_expr::Expr;
use datafusion::physical_plan::ExecutionPlan;
use datafusion::scalar::ScalarValue;
use serde::Serialize;

/// What is asked of a tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    /// Which tree.
    pub of: Of,
    /// One run, or all the report's ('').
    pub run: String,
    /// The node whose part is asked: '' the root.
    pub below: String,
    /// How many levels below it; None all. A list of items is no level: its
    /// items are where it is.
    pub depth: Option<u32>,
    /// Below the first level, no item (a file, function, line, instance,
    /// pass, header) smaller than this part of the node asked below; kinds
    /// of work (parts, the rest) are there whatever their time. 0 all.
    pub least: f64,
}

/// The trees: of compile time, and of the chains of requests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Of {
    #[default]
    Compile,
    Requests,
}

impl Ask {
    /// Of a URL's query: run, below, depth, least.
    pub fn of(tree: Of, params: &[(String, String)]) -> Result<Ask> {
        let mut ask = Ask {
            of: tree,
            ..Default::default()
        };
        for (k, v) in params {
            match k.as_str() {
                "run" => ask.run = v.clone(),
                "below" => ask.below = v.clone(),
                "depth" if v.is_empty() => {}
                "depth" => ask.depth = Some(v.parse().context("depth")?),
                "least" if v.is_empty() => {}
                "least" => ask.least = v.parse().context("least")?,
                _ => bail!("no parameter {k}"),
            }
        }
        if !ask.run.is_empty() && ask.run.parse::<i64>().is_err() {
            bail!("no run {}", ask.run);
        }
        Ok(ask)
    }
}

/// A node of a tree, as it is answered.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Node {
    /// Where it is: the ids of the nodes above it, and its own.
    pub id: String,
    pub parent: Option<String>,
    /// Its place among its parent's children.
    pub ord: u32,
    pub label: String,
    pub kind: &'static str,
    /// What kind of node it is (see tree_what).
    pub what: String,
    /// Its time, with what is below it; of which estimated from samples, and
    /// of how many.
    pub ns: i64,
    pub est_ns: i64,
    pub samples: i64,
    /// Of how many runs, of all the report's.
    pub units: Option<i64>,
    pub file: Option<String>,
    pub function: Option<String>,
    pub line: Option<i64>,
    pub template: Option<String>,
    pub pass: Option<String>,
    /// A few words beside the label: a line's text (`code`), say.
    pub gloss: Option<String>,
    pub code: bool,
    /// Its whole name, where the label is short.
    pub name: Option<String>,
    /// Its children are in an order of their own (the phases).
    pub in_order: bool,
    /// There is more below it than is answered.
    pub more: bool,
    /// Of a node that stands for several left out ("N others"): how many.
    pub count: Option<i64>,
    /// Of a chain of requests: of `ns`, the front end's and optimization's.
    pub front_ns: Option<i64>,
    pub back_ns: Option<i64>,
    /// What is below it, where it is known with it.
    #[serde(skip)]
    children: Option<Vec<Node>>,
    /// What is below it is asked for when it is opened.
    #[serde(skip)]
    opens: bool,
    /// What it is one of, in a list of items.
    #[serde(skip)]
    list_of: &'static str,
}

fn node(
    id: String,
    label: impl Into<String>,
    kind: &'static str,
    what: impl Into<String>,
    ns: i64,
) -> Node {
    Node {
        id,
        label: label.into(),
        kind,
        what: what.into(),
        ns,
        ..Default::default()
    }
}

impl Node {
    fn estimate(mut self, est_ns: i64, samples: i64) -> Node {
        self.est_ns = est_ns;
        self.samples = samples;
        self
    }
}

/// What each kind of node is, as the pages tell it on hover.
pub const WHAT: &[(&str, &str)] = &[
    ("root", "The compile time of the units"),
    ("setup", "compiler start-up"),
    ("frontend", "preprocessing, parsing, template instantiation"),
    (
        "backend",
        "lowering, interprocedural analysis, optimization and code generation",
    ),
    ("output", "assembly and debug info output"),
    ("finish", "shutdown"),
    ("phase", "A phase of the compiler"),
    (
        "preprocessing",
        "Reading the included files: preprocessing and lexing (in C, also parsing them)",
    ),
    (
        "project_headers",
        "Files under the project's directory, without the files they include",
    ),
    (
        "outside_headers",
        "Files outside the project's directory, like the standard library's, without the files they include",
    ),
    (
        "include",
        "A file read by #include, with the files it includes",
    ),
    (
        "gc",
        "GCC's garbage collection while in this phase; it belongs to no pass, function or header",
    ),
    (
        "gnumonic",
        "gnumonic's work in its callbacks while measuring; it is in no other block. Measuring slows GCC down more than this, \
         a tenth or so of a compile in all (GCC's timers it turns on, sampling, GCC calling it after every pass), which is in the other blocks",
    ),
    (
        "undivided",
        "What is left of the front end without preprocessing and function bodies; no samples tell what it is",
    ),
    (
        "whole",
        "Time in passes that work on a unit as a whole, like interprocedural analysis, not on one function",
    ),
    ("front_rest", "What is not told apart"),
    (
        "back_rest",
        "Time in these phases that no pass accounts for",
    ),
    (
        "list",
        "Listed by time; those that are small or many are counted together",
    ),
    (
        "nowhere",
        "Where GCC tells no place: what it does at the end of the unit, say",
    ),
    (
        "file_front",
        "What is done for this file, but reading it: its functions' bodies, what it declares, and what its lines request",
    ),
    (
        "file_back",
        "Optimizing the functions whose bodies the front end has here: those defined in it, and the instances its lines request first",
    ),
    (
        "outside_files_front",
        "Files from outside of the project, like the standard library's: what is done for them but reading them",
    ),
    (
        "outside_files_back",
        "Files from outside of the project, like the standard library's: optimizing the functions whose bodies the front end has there",
    ),
    (
        "declarations",
        "Parsing what the file declares and defines, outside of function bodies",
    ),
    (
        "outside_functions",
        "In no function's body: what lines in class definitions, default arguments or at namespace scope request",
    ),
    (
        "function_front",
        "Its body, and what its lines request: instances of templates, and what they need",
    ),
    (
        "function_back",
        "Optimizing it, and the instances its lines request first",
    ),
    (
        "body_front",
        "Parsing the function's body, without what its lines request",
    ),
    (
        "body_back",
        "Optimizing the function itself, without the instances its lines request",
    ),
    ("function_rest_front", "Without what it requests"),
    (
        "function_rest_back",
        "Optimizing it, without the instances it requests",
    ),
    ("line_front", "What this line requests"),
    ("line_back", "Optimizing what this line requests first"),
    ("line_rest", "The line's own, without what it requests"),
    ("request_function", "A function template's instance"),
    ("request_class", "A class template's instance"),
    ("request_variable", "A variable template's instance"),
    (
        "request_match",
        "Matching a template's arguments: overload resolution, partial specializations, aliases",
    ),
    ("request", "What a line requests"),
    (
        "request_chain",
        "Its front end's time and optimization, with all it requests in turn",
    ),
    (
        "requests",
        "What it requests first, and all they request in turn",
    ),
    ("request_rest_front", "Without what it requests"),
    (
        "request_rest_back",
        "Optimizing it, without the instances it requests",
    ),
    ("pass", "A pass of GCC, with the passes in it"),
    ("pass_rest", "The pass's own time, without the passes in it"),
    (
        "more",
        "Smaller ones, together: opening the row above shows them",
    ),
];

/// The table tree_what: what each kind of node is.
pub fn what_table() -> Result<RecordBatch> {
    Ok(RecordBatch::try_new(
        Arc::new(Schema::new(vec![
            Field::new("what", DataType::Utf8, false),
            Field::new("title", DataType::Utf8, false),
        ])),
        vec![
            Arc::new(StringArray::from_iter_values(WHAT.iter().map(|w| w.0))),
            Arc::new(StringArray::from_iter_values(WHAT.iter().map(|w| w.1))),
        ],
    )?)
}

// ---- What a tree is made of, of one run or of all ----

struct FileRow {
    file: Option<String>,
    name: String,
    project: bool,
    nowhere: bool,
    ns: i64,
    est_ns: i64,
    samples: i64,
    units: i64,
}

struct LineRow {
    part: String,
    function: Option<String>,
    function_name: Option<String>,
    function_line: Option<i64>,
    function_units: i64,
    line: Option<i64>,
    text: Option<String>,
    ns: i64,
    est_ns: i64,
    samples: i64,
    units: i64,
}

struct PartRow {
    phase: String,
    part: String,
    ns: i64,
    units: i64,
}

struct WayRow {
    path: String,
    parent: Option<String>,
    what: Option<String>,
    kind: Option<String>,
    name: Option<String>,
    arguments: Option<String>,
    template: Option<String>,
    ns: i64,
    est_ns: i64,
    samples: i64,
    units: i64,
}

struct IncludeRow {
    node: i64,
    parent: Option<i64>,
    file: String,
    name: String,
    project: bool,
    ns: i64,
}

struct PassRow {
    pass: String,
    parent: Option<String>,
    name: String,
}

struct RunData {
    run: String,
    label: String,
    total: i64,
    phases: Vec<(String, i64)>,
    parts: Vec<PartRow>,
    files: HashMap<&'static str, Vec<FileRow>>,
    /// By phase and file.
    lines: HashMap<(String, String), Vec<LineRow>>,
    whole: Vec<(String, i64)>,
    pipeline: Vec<PassRow>,
    includes: Vec<IncludeRow>,
}

const PICKED: &str = "with picked as (select run from scope_runs where $run = '' or run = cast(nullif($run, '') as int))";

const SIZE: &str = "
select coalesce(sum(r.end_ns - r.start_ns), 0) as total,
       case when $run = '' then 'all units' else min(n.name) end as label
from runs r join picked s on s.run = r.run join run_names n on n.run = r.run";

/// Of every file, what its functions and lines are the cause of in each
/// phase, as caused_in_file has it of one.
const LINES: &str = "
, here as (
  select c.phase, c.file, c.part, c.function, c.line, sum(c.ns) as ns, sum(c.est_ns) as est_ns,
         sum(c.samples) as samples, count(distinct c.run) as units
  from caused c join picked k on k.run = c.run
  where c.file is not null
  group by c.phase, c.file, c.part, c.function, c.line
),
functions_here as (
  select c.phase, c.file, coalesce(c.function, 0) as function, count(distinct c.run) as units
  from caused c join picked k on k.run = c.run
  where c.file is not null and c.part <> 'declarations'
  group by c.phase, c.file, coalesce(c.function, 0)
)
select h.phase, cast(h.file as varchar) as file, h.part, cast(h.function as varchar) as function,
       d.name as function_name, d.line as function_line, coalesce(u.units, 0) as function_units,
       h.line, l.text, h.ns, h.est_ns, h.samples, h.units
from here h
left join functions d on d.function = h.function
left join functions_here u on u.phase = h.phase and u.file = h.file and u.function = coalesce(h.function, 0)
left join source_lines l on l.file = h.file and l.line = h.line";

/// What lines (LIST of 'file:line') request in a phase, by the way to it,
/// as caused_at has it of one.
const WAYS: &str = "
, nodes as (
  select q.run, q.place_file, q.place_line, q.path_id, q.parent_path, q.what, q.instance
  from request_ways q join picked s on s.run = q.run
  where cast(q.place_file as varchar) || ':' || cast(q.place_line as varchar) in (LIST)
),
own as (
  select c.file, c.line, c.path, sum(c.ns) as ns, sum(c.est_ns) as est_ns, sum(c.samples) as samples
  from caused c join picked k on k.run = c.run
  where c.phase = $phase and c.path is not null
    and cast(c.file as varchar) || ':' || cast(c.line as varchar) in (LIST)
  group by c.file, c.line, c.path
),
by_run as (
  select place_file, place_line, path_id, run, min(parent_path) as parent, min(what) as what,
         min(instance) as instance
  from nodes group by place_file, place_line, path_id, run
),
ways as (
  select place_file, place_line, path_id, min(parent) as parent, min(what) as what,
         min(instance) as instance, count(*) as units
  from by_run group by place_file, place_line, path_id
)
select cast(w.place_file as varchar) as file, w.place_line as line, cast(w.path_id as varchar) as path,
       cast(w.parent as varchar) as parent, w.what, i.kind, i.name, i.arguments,
       cast(i.template as varchar) as template, coalesce(o.ns, 0) as ns, coalesce(o.est_ns, 0) as est_ns,
       coalesce(o.samples, 0) as samples, w.units
from ways w
left join own o on o.file = w.place_file and o.line = w.place_line and o.path = w.path_id
left join instances i on i.instance = w.instance";

/// The passes' time on functions (LIST of ids).
const FUNCTION_PASSES: &str = "
select cast(f.function as varchar) as function, cast(f.pass as varchar) as pass, sum(f.ns) as ns
from function_passes f join picked s on s.run = f.run
where f.function in (LIST)
group by f.function, f.pass";

/// A line of a run (or all) in a phase: run, phase, file, line.
type LineKey = (String, &'static str, String, i64);

/// Passes and their own time.
type PassTimes = Vec<(String, i64)>;

/// Trees of compile time, and what they are made of, kept.
#[derive(Default)]
pub struct Flames {
    runs: Mutex<HashMap<String, Arc<RunData>>>,
    /// By run, phase, file and line.
    ways: Mutex<HashMap<LineKey, Arc<Vec<WayRow>>>>,
    /// By run and function.
    passes: Mutex<HashMap<(String, String), Arc<PassTimes>>>,
    /// The chains of requests, by their root.
    requests: Mutex<HashMap<String, Arc<Node>>>,
}

const KEPT: usize = 50_000;

impl Flames {
    /// The nodes of the tree of `ask`: the one asked below first, then what
    /// is below it, depth first.
    pub async fn tree(&self, ctx: &SessionContext, ask: &Ask) -> Result<Vec<Node>> {
        match ask.of {
            Of::Compile => {
                let d = self.run_data(ctx, &ask.run).await?;
                self.walk(ctx, Some(&d), root(&d), ask).await
            }
            Of::Requests => {
                let key = ask.below.split('/').next().unwrap_or_default();
                match self.requests_of(ctx, key).await? {
                    Some(root) => self.walk(ctx, None, (*root).clone(), ask).await,
                    None => Ok(Vec::new()),
                }
            }
        }
    }

    /// The part of a tree asked: below the node of `ask.below` (found from
    /// `root` down), to its depth, the smaller left out. What comes when a
    /// node is opened is of the run's data `d`; a tree without is whole.
    async fn walk(
        &self,
        ctx: &SessionContext,
        d: Option<&RunData>,
        root: Node,
        ask: &Ask,
    ) -> Result<Vec<Node>> {
        let Some(start) = self.find(ctx, d, root, &ask.below).await? else {
            return Ok(Vec::new());
        };
        let least = if ask.least > 0.0 {
            (ask.least * start.ns as f64).ceil() as i64
        } else {
            0
        };
        let mut arena = vec![Slot {
            node: start,
            kids: Vec::new(),
        }];
        let mut level = vec![0];
        let mut depth = 0;
        while !level.is_empty() {
            let last = ask.depth.is_some_and(|k| depth >= k);
            let open: Vec<usize> = level
                .iter()
                .copied()
                .filter(|&i| {
                    let n = &arena[i].node;
                    !last && (depth == 0 || n.ns >= least) && (n.children.is_some() || n.opens)
                })
                .collect();
            let opened: HashSet<usize> = open.iter().copied().collect();
            for &i in &level {
                if !opened.contains(&i) {
                    let n = &mut arena[i].node;
                    n.more = n.opens || n.children.as_ref().is_some_and(|c| !c.is_empty());
                }
            }
            if let Some(d) = d {
                let asked: Vec<&Node> = open.iter().map(|&i| &arena[i].node).collect();
                self.fetch(ctx, d, &asked).await?;
            }
            let mut next = Vec::new();
            let mut smaller = HashMap::new();
            for i in open {
                let kids = match (arena[i].node.children.take(), d) {
                    (Some(kids), _) => kids,
                    (None, Some(d)) => self.expand(d, &arena[i].node),
                    (None, None) => Vec::new(),
                };
                for k in kids {
                    place(&mut arena, i, k, depth == 0, least, &mut next, &mut smaller);
                }
            }
            // What is left out, together: the chart has it where it is.
            let mut smaller: Vec<(usize, Node)> = smaller.into_iter().collect();
            smaller.sort_by_key(|(i, _)| *i);
            for (parent, n) in smaller {
                let at = arena.len();
                arena.push(Slot {
                    node: Node {
                        id: format!("{}/~more", arena[parent].node.id),
                        ..n
                    },
                    kids: Vec::new(),
                });
                arena[parent].kids.push(at);
            }
            level = next;
            depth += 1;
        }
        // Depth first, each with its parent and place.
        let mut out = Vec::with_capacity(arena.len());
        let mut stack = vec![(0, None::<String>, 0u32)];
        while let Some((i, parent, ord)) = stack.pop() {
            let mut n = std::mem::take(&mut arena[i].node);
            n.parent = parent;
            n.ord = ord;
            let id = n.id.clone();
            out.push(n);
            for (k, &c) in arena[i].kids.iter().enumerate().rev() {
                stack.push((c, Some(id.clone()), k as u32));
            }
        }
        Ok(out)
    }

    /// The whole chain of requests of a root ('function:<id>',
    /// 'template:<id>', 'line:<file>:<line>'), asked once; None for no such
    /// root.
    async fn requests_of(&self, ctx: &SessionContext, key: &str) -> Result<Option<Arc<Node>>> {
        if let Some(t) = self.requests.lock().unwrap().get(key) {
            return Ok(Some(Arc::clone(t)));
        }
        let parts: Vec<&str> = key.split(':').collect();
        let (query, params, label_sql, kind): (
            &str,
            Vec<(&str, &str)>,
            Option<String>,
            &'static str,
        ) = match parts[..] {
            ["function", f] => (
                "function_requests",
                vec![("function", digits(f)?)],
                Some(format!(
                    "select name from functions where function = {}",
                    digits(f)?
                )),
                "fn",
            ),
            ["template", t] => (
                "template_requests",
                vec![("template", digits(t)?)],
                Some(format!(
                    "select name from templates where template = {}",
                    digits(t)?
                )),
                "group",
            ),
            ["line", f, l] => (
                "line_requests",
                vec![("file", digits(f)?), ("line", digits(l)?)],
                None,
                "place",
            ),
            _ => return Ok(None),
        };
        let label = match label_sql {
            Some(sql) => {
                let mut name = None;
                for b in &sql_of(ctx, &sql, &[]).await? {
                    let names = text(b, "name")?;
                    if b.num_rows() > 0 {
                        name = s(&names, 0);
                    }
                }
                match name {
                    Some(name) => name,
                    None => return Ok(None),
                }
            }
            None => format!("line {}", parts[2]),
        };
        let batches = sql_of(ctx, &named_sql(query)?, &params).await?;
        let mut rows = Vec::new();
        for b in &batches {
            let (path, parent, instance, kind) = (
                text(b, "path")?,
                text(b, "parent")?,
                text(b, "instance")?,
                text(b, "kind")?,
            );
            let (name, arguments, template) = (
                text(b, "name")?,
                text(b, "arguments")?,
                text(b, "template")?,
            );
            let (front, est, samples, back, units) = (
                int(b, "front_ns")?,
                int(b, "est_ns")?,
                int(b, "samples")?,
                int(b, "back_ns")?,
                int(b, "units")?,
            );
            for i in 0..b.num_rows() {
                rows.push(ChainRow {
                    path: path.value(i).to_owned(),
                    parent: s(&parent, i),
                    instance: s(&instance, i),
                    kind: s(&kind, i),
                    name: s(&name, i),
                    arguments: s(&arguments, i),
                    template: s(&template, i),
                    front_ns: front.value(i),
                    est_ns: est.value(i),
                    samples: samples.value(i),
                    back_ns: back.value(i),
                    units: units.value(i),
                });
            }
        }
        // Of what requests nothing, no tree.
        if rows.is_empty() {
            return Ok(None);
        }
        let tree = Arc::new(chains(key, &label, kind, &rows));
        let mut kept = self.requests.lock().unwrap();
        if kept.len() > 64 {
            kept.clear();
        }
        kept.insert(key.to_owned(), Arc::clone(&tree));
        Ok(Some(tree))
    }

    /// Of a run, or all (''), what its trees are made of, asked once.
    async fn run_data(&self, ctx: &SessionContext, run: &str) -> Result<Arc<RunData>> {
        if let Some(d) = self.runs.lock().unwrap().get(run) {
            return Ok(Arc::clone(d));
        }
        let d = Arc::new(load(ctx, run).await?);
        let mut runs = self.runs.lock().unwrap();
        if runs.len() > 16 {
            runs.clear();
        }
        runs.insert(run.to_owned(), Arc::clone(&d));
        Ok(d)
    }

    /// The node of an id, from the root down; None where there is none.
    async fn find(
        &self,
        ctx: &SessionContext,
        d: Option<&RunData>,
        root: Node,
        below: &str,
    ) -> Result<Option<Node>> {
        let mut at = root;
        loop {
            if at.id == below {
                return Ok(Some(at));
            }
            let kids = match (at.children.take(), d) {
                (Some(kids), _) => kids,
                (None, Some(d)) if at.opens => {
                    self.fetch(ctx, d, &[&at]).await?;
                    self.expand(d, &at)
                }
                _ => return Ok(None),
            };
            let on_way = |n: &Node| n.id == below || below.starts_with(&format!("{}/", n.id));
            let mut next = None;
            for k in kids {
                if k.kind == "list" && k.id != below {
                    if let Some(item) = k.children.iter().flatten().find(|n| on_way(n)) {
                        next = Some(item.clone());
                        break;
                    }
                } else if on_way(&k) {
                    next = Some(k);
                    break;
                }
            }
            match next {
                Some(n) => at = n,
                None => return Ok(None),
            }
        }
    }

    /// What opening these nodes asks of the database, asked at once: the
    /// ways from lines, and the passes on functions.
    async fn fetch(&self, ctx: &SessionContext, d: &RunData, nodes: &[&Node]) -> Result<()> {
        for phase in ["front", "back"] {
            let line = format!("line_{phase}");
            let wanted: Vec<(String, i64)> = {
                let ways = self.ways.lock().unwrap();
                nodes
                    .iter()
                    .filter(|n| n.what == line)
                    .filter_map(|n| Some((n.file.clone()?, n.line?)))
                    .filter(|(f, l)| !ways.contains_key(&(d.run.clone(), phase, f.clone(), *l)))
                    .collect()
            };
            if wanted.is_empty() {
                continue;
            }
            let list = wanted
                .iter()
                .map(|(f, l)| Ok(format!("'{}:{l}'", digits(f)?)))
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            let sql = format!("{PICKED}{}", WAYS.replace("LIST", &list));
            let batches = sql_of(ctx, &sql, &[("run", &d.run), ("phase", phase)]).await?;
            let mut by_line: HashMap<(String, i64), Vec<WayRow>> =
                wanted.iter().map(|k| (k.clone(), Vec::new())).collect();
            for b in &batches {
                let (file, line) = (text(b, "file")?, int(b, "line")?);
                let (path, parent, what, kind) = (
                    text(b, "path")?,
                    text(b, "parent")?,
                    text(b, "what")?,
                    text(b, "kind")?,
                );
                let (name, arguments, template) = (
                    text(b, "name")?,
                    text(b, "arguments")?,
                    text(b, "template")?,
                );
                let (ns, est, samples, units) = (
                    int(b, "ns")?,
                    int(b, "est_ns")?,
                    int(b, "samples")?,
                    int(b, "units")?,
                );
                for i in 0..b.num_rows() {
                    let key = (file.value(i).to_owned(), line.value(i));
                    by_line.entry(key).or_default().push(WayRow {
                        path: path.value(i).to_owned(),
                        parent: s(&parent, i),
                        what: s(&what, i),
                        kind: s(&kind, i),
                        name: s(&name, i),
                        arguments: s(&arguments, i),
                        template: s(&template, i),
                        ns: ns.value(i),
                        est_ns: est.value(i),
                        samples: samples.value(i),
                        units: units.value(i),
                    });
                }
            }
            let mut ways = self.ways.lock().unwrap();
            if ways.len() > KEPT {
                ways.clear();
            }
            for ((f, l), rows) in by_line {
                ways.insert((d.run.clone(), phase, f, l), Arc::new(rows));
            }
        }
        let wanted: Vec<String> = {
            let passes = self.passes.lock().unwrap();
            nodes
                .iter()
                .filter(|n| n.what == "body_back")
                .filter_map(|n| n.function.clone())
                .filter(|f| !passes.contains_key(&(d.run.clone(), f.clone())))
                .collect()
        };
        if !wanted.is_empty() {
            let list = wanted
                .iter()
                .map(|f| digits(f))
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            let sql = format!("{PICKED}{}", FUNCTION_PASSES.replace("LIST", &list));
            let batches = sql_of(ctx, &sql, &[("run", &d.run)]).await?;
            let mut by_function: HashMap<String, Vec<(String, i64)>> =
                wanted.iter().map(|f| (f.clone(), Vec::new())).collect();
            for b in &batches {
                let (function, pass, ns) = (text(b, "function")?, text(b, "pass")?, int(b, "ns")?);
                for i in 0..b.num_rows() {
                    by_function
                        .entry(function.value(i).to_owned())
                        .or_default()
                        .push((pass.value(i).to_owned(), ns.value(i)));
                }
            }
            let mut passes = self.passes.lock().unwrap();
            if passes.len() > KEPT {
                passes.clear();
            }
            for (f, rows) in by_function {
                passes.insert((d.run.clone(), f), Arc::new(rows));
            }
        }
        Ok(())
    }

    /// What is below a node whose children come when it is opened (asked
    /// for by `fetch` first).
    fn expand(&self, d: &RunData, n: &Node) -> Vec<Node> {
        match n.what.as_str() {
            "root" => phases(d),
            "frontend" => front_end(d, n.ns),
            "backend" => optimization(d, n.ns),
            "preprocessing" => includes(d, &n.id),
            "whole" => pass_blocks(d, &d.whole, &n.id),
            "file_front" | "file_back" => {
                let phase = if n.what == "file_front" {
                    "front"
                } else {
                    "back"
                };
                n.file
                    .as_deref()
                    .map_or_else(Vec::new, |f| in_file(d, phase, f, &n.id))
            }
            "line_front" | "line_back" => {
                let phase = if n.what == "line_front" {
                    "front"
                } else {
                    "back"
                };
                let (Some(file), Some(line)) = (n.file.clone(), n.line) else {
                    return Vec::new();
                };
                let rows = self
                    .ways
                    .lock()
                    .unwrap()
                    .get(&(d.run.clone(), phase, file, line))
                    .cloned();
                rows.map_or_else(Vec::new, |rows| ways(d, phase, n, &rows))
            }
            "body_back" => {
                let Some(f) = n.function.clone() else {
                    return Vec::new();
                };
                let own = self
                    .passes
                    .lock()
                    .unwrap()
                    .get(&(d.run.clone(), f))
                    .cloned();
                own.map_or_else(Vec::new, |own| pass_blocks(d, &own, &n.id))
            }
            _ => Vec::new(),
        }
    }
}

struct Slot {
    node: Node,
    kids: Vec<usize>,
}

/// Kinds of work, there whatever their time; the rest are items.
fn is_work(kind: &str) -> bool {
    matches!(
        kind,
        "root" | "phase" | "part" | "list" | "whole" | "rest" | "gc"
    )
}

/// A child into the answer, where it is large enough (or `all`); a list
/// with its items, which are of the next level.
fn place(
    arena: &mut Vec<Slot>,
    parent: usize,
    mut k: Node,
    all: bool,
    least: i64,
    next: &mut Vec<usize>,
    smaller: &mut HashMap<usize, Node>,
) {
    if !all && !is_work(k.kind) && k.ns < least {
        arena[parent].node.more = true;
        let n = smaller
            .entry(parent)
            .or_insert_with(|| node(String::new(), "", "omitted", "more", 0));
        n.samples += k.samples;
        n.est_ns += k.est_ns;
        n.ns += k.ns;
        let count = n.count.unwrap_or(0) + 1;
        n.count = Some(count);
        n.label = format!("{count} others");
        return;
    }
    let list = k.kind == "list";
    let items = if list {
        k.children.take().unwrap_or_default()
    } else {
        Vec::new()
    };
    let at = arena.len();
    arena.push(Slot {
        node: k,
        kids: Vec::new(),
    });
    arena[parent].kids.push(at);
    if list {
        for item in items {
            place(arena, at, item, all, least, next, smaller);
        }
    } else {
        next.push(at);
    }
}

fn units(d: &RunData, n: i64) -> Option<i64> {
    d.run.is_empty().then_some(n)
}

fn root(d: &RunData) -> Node {
    Node {
        in_order: true,
        opens: true,
        ..node(String::new(), d.label.clone(), "root", "root", d.total)
    }
}

const OPTIMIZATION: [&str; 4] = ["lowering", "ipa", "late_ipa", "optimize_codegen"];

fn phases(d: &RunData) -> Vec<Node> {
    let back: i64 = d
        .phases
        .iter()
        .filter(|(p, _)| OPTIMIZATION.contains(&p.as_str()))
        .map(|p| p.1)
        .sum();
    let mut out = Vec::new();
    let mut back_done = false;
    for (phase, ns) in &d.phases {
        let n = if OPTIMIZATION.contains(&phase.as_str()) {
            if back_done {
                continue;
            }
            back_done = true;
            node(
                "back".into(),
                "optimization and code generation",
                "phase",
                "backend",
                back,
            )
        } else if phase == "frontend" {
            node("front".into(), "front end", "phase", "frontend", *ns)
        } else {
            let what = if WHAT.iter().any(|w| w.0 == phase) {
                phase.as_str()
            } else {
                "phase"
            };
            node(phase.clone(), phase.clone(), "phase", what, *ns)
        };
        if n.ns > 0 {
            let opens = n.what == "frontend" || n.what == "backend";
            out.push(Node { opens, ..n });
        }
    }
    out
}

fn part_node(d: &RunData, at: &str, p: &PartRow) -> Node {
    let (kind, what) = match p.part.as_str() {
        "garbage collection" => ("gc", "gc"),
        "gnumonic" => ("gc", "gnumonic"),
        "not divided" => ("rest", "undivided"),
        "passes on whole units" => ("whole", "whole"),
        "project headers" => ("part", "project_headers"),
        _ => ("part", "outside_headers"),
    };
    Node {
        units: units(d, p.units),
        opens: kind == "whole",
        ..node(format!("{at}/{what}"), p.part.clone(), kind, what, p.ns)
    }
}

fn front_end(d: &RunData, ns: i64) -> Vec<Node> {
    let mut kids = Vec::new();
    let read: Vec<&PartRow> = d
        .parts
        .iter()
        .filter(|p| {
            p.phase == "front" && (p.part == "project headers" || p.part == "headers from outside")
        })
        .collect();
    if !read.is_empty() {
        let mut pre = node(
            "front/pre".into(),
            "preprocessing",
            "part",
            "preprocessing",
            read.iter().map(|p| p.ns).sum(),
        );
        if d.run.is_empty() {
            pre.children = Some(read.iter().map(|p| part_node(d, "front/pre", p)).collect());
        } else {
            pre.opens = true;
        }
        kids.push(pre);
    }
    let first = kids.len();
    kids.extend(files(d, "front"));
    let end = kids.len();
    kids.extend(
        d.parts
            .iter()
            .filter(|p| {
                p.phase == "front"
                    && p.ns > 0
                    && matches!(
                        p.part.as_str(),
                        "garbage collection" | "gnumonic" | "not divided"
                    )
            })
            .map(|p| part_node(d, "front", p)),
    );
    // What rounding the samples' parts loses goes to the largest file of the project.
    let left = ns - kids.iter().map(|k| k.ns).sum::<i64>();
    let largest = (first..end)
        .filter(|&i| kids[i].kind == "header")
        .max_by_key(|&i| kids[i].ns);
    if let Some(i) = largest
        && left.abs() * 1000 < ns
    {
        kids[i].ns += left;
    }
    listed_of("front", &mut kids);
    with_rest(ns, &mut kids, "front/rest", "not attributed", "front_rest");
    kids
}

fn optimization(d: &RunData, ns: i64) -> Vec<Node> {
    let mut kids = files(d, "back");
    kids.extend(
        d.parts
            .iter()
            .filter(|p| p.phase == "back" && p.ns > 0)
            .map(|p| part_node(d, "back", p)),
    );
    listed_of("back", &mut kids);
    with_rest(ns, &mut kids, "back/rest", "outside any pass", "back_rest");
    kids
}

/// The files a phase's time is caused in: those of the project one by one,
/// the others together.
fn files(d: &RunData, phase: &'static str) -> Vec<Node> {
    let rows = d.files.get(phase).map_or(&[][..], Vec::as_slice);
    let file_node = |f: &FileRow| -> Node {
        let n = if f.nowhere {
            node(
                format!("{phase}/nowhere"),
                "no place in the source",
                "part",
                "nowhere",
                f.ns,
            )
        } else {
            let id = f.file.as_deref().unwrap_or("?");
            Node {
                file: f.file.clone(),
                name: Some(f.name.clone()),
                list_of: "files of the project",
                opens: f.file.is_some(),
                ..node(
                    format!("{phase}/file:{id}"),
                    f.name.clone(),
                    "header",
                    format!("file_{phase}"),
                    f.ns,
                )
            }
        };
        Node {
            units: units(d, f.units),
            ..n.estimate(f.est_ns, f.samples)
        }
    };
    let mut out: Vec<Node> = rows
        .iter()
        .filter(|f| f.project || f.nowhere)
        .map(file_node)
        .collect();
    let outside: Vec<&FileRow> = rows.iter().filter(|f| !f.project && !f.nowhere).collect();
    if !outside.is_empty() {
        let sum = |g: fn(&FileRow) -> i64| outside.iter().map(|f| g(f)).sum::<i64>();
        out.push(Node {
            children: Some(outside.iter().map(|f| file_node(f)).collect()),
            ..node(
                format!("{phase}/~outside"),
                "files from outside",
                "list",
                format!("outside_files_{phase}"),
                sum(|f| f.ns),
            )
            .estimate(sum(|f| f.est_ns), sum(|f| f.samples))
        });
    }
    out
}

/// What a file is the cause of in a phase: what it declares, its functions
/// with their lines, and lines outside of functions.
fn in_file(d: &RunData, phase: &'static str, file: &str, at: &str) -> Vec<Node> {
    let Some(rows) = d.lines.get(&(phase.to_owned(), file.to_owned())) else {
        return Vec::new();
    };
    let back = phase == "back";
    let mut out = Vec::new();
    let declared: Vec<&LineRow> = rows.iter().filter(|r| r.part == "declarations").collect();
    if !declared.is_empty() {
        let sum = |g: fn(&LineRow) -> i64| declared.iter().map(|r| g(r)).sum::<i64>();
        out.push(Node {
            units: units(d, declared.iter().map(|r| r.units).max().unwrap_or(0)),
            ..node(
                format!("{at}/decl"),
                "declarations",
                "part",
                "declarations",
                sum(|r| r.ns),
            )
            .estimate(sum(|r| r.est_ns), sum(|r| r.samples))
        });
    }
    let mut order: Vec<Option<&str>> = Vec::new();
    let mut by_function: HashMap<Option<&str>, Vec<&LineRow>> = HashMap::new();
    for r in rows.iter().filter(|r| r.part != "declarations") {
        let f = r.function.as_deref();
        by_function.entry(f).or_insert_with(|| {
            order.push(f);
            Vec::new()
        });
        by_function.get_mut(&f).unwrap().push(r);
    }
    for f in order {
        let list = &by_function[&f];
        let first = list[0];
        let id = format!("{at}/fn:{}", f.unwrap_or("-"));
        let mut n = match f {
            None => node(
                id.clone(),
                "outside of functions",
                "part",
                "outside_functions",
                0,
            ),
            Some(f) => Node {
                function: Some(f.to_owned()),
                gloss: first.function_line.map(|l| format!("line {l}")),
                list_of: "functions",
                ..node(
                    id.clone(),
                    first.function_name.clone().unwrap_or_else(|| "?".into()),
                    if back { "fn" } else { "request" },
                    format!("function_{phase}"),
                    0,
                )
            },
        };
        n.units = units(d, first.function_units);
        let mut kids = Vec::new();
        for r in list {
            n.ns += r.ns;
            n.est_ns += r.est_ns;
            n.samples += r.samples;
            if r.part == "itself" {
                kids.push(Node {
                    units: units(d, r.units),
                    function: f.map(str::to_owned),
                    opens: back && f.is_some(),
                    ..node(
                        format!("{id}/body"),
                        if back { "itself" } else { "its body" },
                        "part",
                        format!("body_{phase}"),
                        r.ns,
                    )
                    .estimate(r.est_ns, r.samples)
                });
            } else if let Some(line) = r.line {
                kids.push(Node {
                    gloss: r.text.as_deref().map(|t| t.trim().to_owned()),
                    code: r.text.is_some(),
                    list_of: "lines",
                    file: Some(file.to_owned()),
                    line: Some(line),
                    units: units(d, r.units),
                    opens: true,
                    ..node(
                        format!("{id}/line:{line}"),
                        format!("line {line}"),
                        "place",
                        format!("line_{phase}"),
                        r.ns,
                    )
                    .estimate(r.est_ns, r.samples)
                });
            }
        }
        listed_of(&id, &mut kids);
        with_rest(
            n.ns,
            &mut kids,
            &format!("{id}/rest"),
            "itself",
            &format!("function_rest_{phase}"),
        );
        n.children = Some(kids);
        out.push(n);
    }
    out.sort_by_key(|n| std::cmp::Reverse(n.ns));
    listed_of(at, &mut out);
    out
}

struct ChainRow {
    path: String,
    parent: Option<String>,
    instance: Option<String>,
    kind: Option<String>,
    name: Option<String>,
    arguments: Option<String>,
    template: Option<String>,
    front_ns: i64,
    est_ns: i64,
    samples: i64,
    back_ns: i64,
    units: i64,
}

/// The ways of requests as one tree: the same instance under the same one
/// together, wherever it was requested from; each with its front end's
/// time and optimization's, and all below it.
fn chains(key: &str, label: &str, kind: &'static str, rows: &[ChainRow]) -> Node {
    struct Acc<'a> {
        row: Option<&'a ChainRow>,
        front: i64,
        back: i64,
        est: i64,
        samples: i64,
        units: i64,
        kids: Vec<usize>,
        by: HashMap<String, usize>,
    }
    fn new(row: Option<&ChainRow>) -> Acc<'_> {
        Acc {
            row,
            front: 0,
            back: 0,
            est: 0,
            samples: 0,
            units: 0,
            kids: Vec::new(),
            by: HashMap::new(),
        }
    }
    let by_path: HashMap<&str, usize> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.path.as_str(), i))
        .collect();
    let mut accs = vec![new(None)];
    let mut at: HashMap<usize, usize> = HashMap::new();
    // A way's place is that of the one above it: those above first.
    for start in 0..rows.len() {
        let mut up = Vec::new();
        let mut i = start;
        loop {
            if at.contains_key(&i) {
                break;
            }
            up.push(i);
            match rows[i].parent.as_deref().and_then(|p| by_path.get(p)) {
                Some(&p) if !up.contains(&p) => i = p,
                _ => break,
            }
        }
        for &i in up.iter().rev() {
            let r = &rows[i];
            let above = r
                .parent
                .as_deref()
                .and_then(|p| by_path.get(p))
                .and_then(|p| at.get(p))
                .copied()
                .unwrap_or(0);
            let id = r.instance.clone().unwrap_or_else(|| format!("p{}", r.path));
            let a = match accs[above].by.get(&id) {
                Some(&a) => a,
                None => {
                    accs.push(new(Some(r)));
                    let a = accs.len() - 1;
                    accs[above].by.insert(id, a);
                    accs[above].kids.push(a);
                    a
                }
            };
            let acc = &mut accs[a];
            acc.front += r.front_ns;
            acc.back += r.back_ns;
            acc.est += r.est_ns;
            acc.samples += r.samples;
            acc.units = acc.units.max(r.units);
            at.insert(i, a);
        }
    }
    fn build(accs: &[Acc], a: usize, id: String) -> Node {
        let acc = &accs[a];
        let mut kids: Vec<Node> = acc
            .kids
            .iter()
            .map(|&k| {
                let r = accs[k].row.expect("a way");
                let step = match &r.instance {
                    Some(i) => format!("i:{i}"),
                    None => format!("p:{}", r.path),
                };
                build(accs, k, format!("{id}/{step}"))
            })
            .filter(|k| k.ns > 0)
            .collect();
        kids.sort_by_key(|k| std::cmp::Reverse(k.ns));
        let front = acc.front + kids.iter().filter_map(|k| k.front_ns).sum::<i64>();
        let back = acc.back + kids.iter().filter_map(|k| k.back_ns).sum::<i64>();
        let est = acc.est + kids.iter().map(|k| k.est_ns).sum::<i64>();
        let samples = acc.samples + kids.iter().map(|k| k.samples).sum::<i64>();
        let mut n = match acc.row {
            Some(r) => {
                let kind = r.kind.as_deref().unwrap_or("");
                let what = match kind {
                    "function" | "class" | "variable" | "match" => format!("request_{kind}"),
                    _ => "request_chain".to_owned(),
                };
                Node {
                    template: r.template.clone(),
                    units: (acc.units > 0).then_some(acc.units),
                    ..node(
                        id,
                        instance_name(r.name.as_deref(), r.arguments.as_deref()),
                        "request",
                        what,
                        front + back,
                    )
                }
            }
            None => node(id, "", "root", "requests", front + back),
        };
        n.front_ns = Some(front);
        n.back_ns = Some(back);
        n.est_ns = est;
        n.samples = samples;
        n.children = Some(kids);
        n
    }
    let mut root = build(&accs, 0, key.to_owned());
    root.label = label.to_owned();
    root.kind = kind;
    root
}

/// An instance by its name, with its arguments where the name leaves them out.
fn instance_name(name: Option<&str>, arguments: Option<&str>) -> String {
    let name = name.unwrap_or("?");
    match arguments {
        None | Some("") => name.to_owned(),
        Some(a) => match name.find("<...>") {
            None => format!("{name}<{a}>"),
            Some(at) => format!("{}<{a}>{}", &name[..at], &name[at + 5..]),
        },
    }
}

/// What a line requests, by the way to it.
fn ways(d: &RunData, phase: &'static str, line: &Node, rows: &[WayRow]) -> Vec<Node> {
    let paths: HashSet<&str> = rows.iter().map(|r| r.path.as_str()).collect();
    let mut below: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        let parent = r.parent.as_deref().filter(|p| paths.contains(p));
        below.entry(parent).or_default().push(i);
    }
    fn build(
        d: &RunData,
        phase: &'static str,
        rows: &[WayRow],
        below: &HashMap<Option<&str>, Vec<usize>>,
        i: usize,
        at: &str,
    ) -> Option<Node> {
        let r = &rows[i];
        let id = format!("{at}/w:{}", r.path);
        let mut kids: Vec<Node> = below
            .get(&Some(r.path.as_str()))
            .into_iter()
            .flatten()
            .filter_map(|&c| build(d, phase, rows, below, c, &id))
            .collect();
        let ns = r.ns + kids.iter().map(|k| k.ns).sum::<i64>();
        if ns <= 0 {
            return None;
        }
        let est = r.est_ns + kids.iter().map(|k| k.est_ns).sum::<i64>();
        let samples = r.samples + kids.iter().map(|k| k.samples).sum::<i64>();
        if !kids.is_empty() && r.ns > 0 {
            kids.push(
                node(
                    format!("{id}/rest"),
                    "itself",
                    "rest",
                    format!("request_rest_{phase}"),
                    r.ns,
                )
                .estimate(r.est_ns, r.samples),
            );
        }
        let kind = r.kind.as_deref().or(r.what.as_deref()).unwrap_or("");
        let what = match kind {
            "function" | "class" | "variable" | "match" => format!("request_{kind}"),
            _ => "request".to_owned(),
        };
        Some(Node {
            units: units(d, r.units),
            template: r.template.clone(),
            children: Some(kids),
            ..node(
                id,
                instance_name(r.name.as_deref(), r.arguments.as_deref()),
                if phase == "back" { "fn" } else { "request" },
                what,
                ns,
            )
            .estimate(est, samples)
        })
    }
    let mut out: Vec<Node> = below
        .get(&None)
        .into_iter()
        .flatten()
        .filter_map(|&i| build(d, phase, rows, &below, i, &line.id))
        .collect();
    let covered: i64 = out.iter().map(|w| w.ns).sum();
    if !out.is_empty() && line.ns - covered > 0 {
        out.push(node(
            format!("{}/rest", line.id),
            "itself",
            "rest",
            "line_rest",
            line.ns - covered,
        ));
    }
    out
}

/// The passes of `own` (pass, its own time) in GCC's pipeline, each with
/// those in it, the largest first.
fn pass_blocks(d: &RunData, own: &[(String, i64)], at: &str) -> Vec<Node> {
    let of: HashMap<&str, &PassRow> = d.pipeline.iter().map(|p| (p.pass.as_str(), p)).collect();
    let mine: HashMap<&str, i64> = own
        .iter()
        .filter(|p| p.1 > 0)
        .map(|(p, ns)| (p.as_str(), *ns))
        .collect();
    // Each pass with time, and those it is in.
    let mut nested: HashMap<Option<&str>, Vec<&str>> = HashMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for &pass in mine.keys() {
        let mut p = pass;
        while seen.insert(p) {
            let parent = of
                .get(p)
                .and_then(|r| r.parent.as_deref())
                .filter(|q| of.contains_key(q));
            nested.entry(parent).or_default().push(p);
            match parent {
                Some(q) => p = q,
                None => break,
            }
        }
    }
    fn block(
        of: &HashMap<&str, &PassRow>,
        mine: &HashMap<&str, i64>,
        nested: &HashMap<Option<&str>, Vec<&str>>,
        pass: &str,
        at: &str,
    ) -> Node {
        let id = format!("{at}/p:{pass}");
        let own = mine.get(pass).copied().unwrap_or(0);
        let mut kids: Vec<Node> = nested
            .get(&Some(pass))
            .into_iter()
            .flatten()
            .map(|p| block(of, mine, nested, p, &id))
            .collect();
        if !kids.is_empty() && own > 0 {
            kids.push(node(
                format!("{id}/rest"),
                "itself",
                "rest",
                "pass_rest",
                own,
            ));
        }
        kids.sort_by_key(|n| std::cmp::Reverse(n.ns));
        let ns = own
            + kids
                .iter()
                .filter(|k| k.kind != "rest")
                .map(|k| k.ns)
                .sum::<i64>();
        let name = of.get(pass).map_or("?", |p| p.name.as_str());
        Node {
            pass: Some(pass.to_owned()),
            children: Some(kids),
            ..node(id, name, "pass", "pass", ns)
        }
    }
    let mut out: Vec<Node> = nested
        .get(&None)
        .into_iter()
        .flatten()
        .map(|p| block(&of, &mine, &nested, p, at))
        .collect();
    out.sort_by_key(|n| std::cmp::Reverse(n.ns));
    out
}

/// What a run read by #include, in the order it read the files; the reads
/// of a file by the same one together.
fn includes(d: &RunData, at: &str) -> Vec<Node> {
    struct Read<'a> {
        row: &'a IncludeRow,
        ns: i64,
        kids: Vec<usize>,
    }
    let mut reads: Vec<Read> = Vec::new();
    let mut top: Vec<usize> = Vec::new();
    let mut index: HashMap<(Option<usize>, &str), usize> = HashMap::new();
    let mut placed: HashMap<i64, usize> = HashMap::new();
    for r in &d.includes {
        let parent = r.parent.and_then(|p| placed.get(&p).copied());
        let i = *index.entry((parent, r.file.as_str())).or_insert_with(|| {
            reads.push(Read {
                row: r,
                ns: 0,
                kids: Vec::new(),
            });
            let i = reads.len() - 1;
            match parent {
                Some(p) => reads[p].kids.push(i),
                None => top.push(i),
            }
            i
        });
        reads[i].ns += r.ns;
        placed.insert(r.node, i);
    }
    fn build(reads: &[Read], i: usize, at: &str) -> Node {
        let r = &reads[i];
        let id = format!("{at}/h:{}", r.row.file);
        Node {
            file: r.row.project.then(|| r.row.file.clone()),
            name: Some(r.row.name.clone()),
            children: Some(r.kids.iter().map(|&k| build(reads, k, &id)).collect()),
            ..node(id, r.row.name.clone(), "header", "include", r.ns)
        }
    }
    top.iter().map(|&i| build(&reads, i, at)).collect()
}

/// Where kinds of work and items (files, functions, lines...) are children
/// of a node together, the items into a list of their own: the kinds of
/// work are told whatever their time, the items by time.
fn listed_of(at: &str, kids: &mut Vec<Node>) {
    let apart = |k: &Node| matches!(k.kind, "part" | "list" | "whole" | "rest" | "gc");
    if !kids.iter().any(|k| matches!(k.kind, "part" | "whole")) {
        return;
    }
    if !kids.iter().any(|k| !apart(k) && k.kind != "omitted") {
        return;
    }
    let all = std::mem::take(kids);
    let (work, items): (Vec<Node>, Vec<Node>) = all.into_iter().partition(apart);
    let mut kinds: Vec<&str> = Vec::new();
    for item in &items {
        if !item.list_of.is_empty() && !kinds.contains(&item.list_of) {
            kinds.push(item.list_of);
        }
    }
    let label = if kinds.is_empty() {
        "the rest".to_owned()
    } else {
        kinds.join(" and ")
    };
    let sum = |g: fn(&Node) -> i64| items.iter().map(g).sum::<i64>();
    let list = Node {
        ..node(format!("{at}/~items"), label, "list", "list", sum(|n| n.ns))
            .estimate(sum(|n| n.est_ns), sum(|n| n.samples))
    };
    let list = Node {
        children: Some(items),
        ..list
    };
    // Before other lists, like the files from outside.
    let (lists, work): (Vec<Node>, Vec<Node>) = work.into_iter().partition(|k| k.kind == "list");
    kids.extend(work);
    kids.push(list);
    kids.extend(lists);
}

/// A node for the part of `ns` the children do not cover.
fn with_rest(ns: i64, kids: &mut Vec<Node>, id: &str, label: &str, what: &str) {
    let covered: i64 = kids.iter().map(|k| k.ns).sum();
    if ns - covered > 0 && !kids.is_empty() {
        kids.push(node(id.to_owned(), label, "rest", what, ns - covered));
    }
}

/// An id of the database, checked to be one before it goes into SQL.
fn digits(s: &str) -> Result<&str> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        bail!("not an id: {s}");
    }
    Ok(s)
}

// ---- Asking the database ----

fn named_sql(name: &str) -> Result<String> {
    super::query::named_queries()
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, sql)| sql)
        .with_context(|| format!("no query {name}"))
}

async fn sql_of(
    ctx: &SessionContext,
    sql: &str,
    params: &[(&str, &str)],
) -> Result<Vec<RecordBatch>> {
    use datafusion::common::ParamValues;
    let df = ctx.sql(sql).await?;
    let df = if params.is_empty() {
        df
    } else {
        df.with_param_values(ParamValues::Map(
            params
                .iter()
                .map(|(k, v)| (k.to_string(), ScalarValue::Utf8(Some(v.to_string())).into()))
                .collect(),
        ))?
    };
    Ok(df.collect().await?)
}

/// Asked on a task of its own, for the questions of a tree to be asked at once.
fn spawn(
    ctx: &SessionContext,
    sql: String,
    params: Vec<(&'static str, String)>,
) -> tokio::task::JoinHandle<Result<Vec<RecordBatch>>> {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let params: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        sql_of(&ctx, &sql, &params).await
    })
}

async fn load(ctx: &SessionContext, run: &str) -> Result<RunData> {
    let r = || vec![("run", run.to_owned())];
    let size = spawn(ctx, format!("{PICKED}{SIZE}"), r());
    let phases = spawn(ctx, named_sql("phases")?, r());
    let parts = spawn(ctx, named_sql("compile_parts")?, r());
    let front = spawn(
        ctx,
        named_sql("caused_files")?,
        vec![("run", run.to_owned()), ("phase", "front".into())],
    );
    let back = spawn(
        ctx,
        named_sql("caused_files")?,
        vec![("run", run.to_owned()), ("phase", "back".into())],
    );
    let lines = spawn(ctx, format!("{PICKED}{LINES}"), r());
    let whole = spawn(ctx, named_sql("whole_passes")?, r());
    let pipeline = spawn(ctx, named_sql("pass_tree")?, vec![]);
    let includes = (!run.is_empty())
        .then(|| Ok::<_, anyhow::Error>(spawn(ctx, named_sql("include_tree")?, r())))
        .transpose()?;
    let join = |h: tokio::task::JoinHandle<Result<Vec<RecordBatch>>>| async move {
        h.await.context("a question of the tree")?
    };

    let mut d = RunData {
        run: run.to_owned(),
        label: String::new(),
        total: 0,
        phases: Vec::new(),
        parts: Vec::new(),
        files: HashMap::new(),
        lines: HashMap::new(),
        whole: Vec::new(),
        pipeline: Vec::new(),
        includes: Vec::new(),
    };
    for b in &join(size).await? {
        let (total, label) = (int(b, "total")?, text(b, "label")?);
        if b.num_rows() > 0 {
            d.total = total.value(0);
            d.label = s(&label, 0).unwrap_or_else(|| "?".into());
        }
    }
    for b in &join(phases).await? {
        let (phase, ns) = (text(b, "phase")?, int(b, "ns")?);
        for i in 0..b.num_rows() {
            d.phases.push((phase.value(i).to_owned(), ns.value(i)));
        }
    }
    for b in &join(parts).await? {
        let (phase, part, ns, units) = (
            text(b, "phase")?,
            text(b, "part")?,
            int(b, "ns")?,
            int(b, "units")?,
        );
        for i in 0..b.num_rows() {
            d.parts.push(PartRow {
                phase: phase.value(i).to_owned(),
                part: part.value(i).to_owned(),
                ns: if ns.is_null(i) { 0 } else { ns.value(i) },
                units: units.value(i),
            });
        }
    }
    for (phase, h) in [("front", front), ("back", back)] {
        let mut rows = Vec::new();
        for b in &join(h).await? {
            let (file, name, project, nowhere) = (
                text(b, "file")?,
                text(b, "name")?,
                flag(b, "project")?,
                flag(b, "nowhere")?,
            );
            let (ns, est, samples, units) = (
                int(b, "ns")?,
                int(b, "est_ns")?,
                int(b, "samples")?,
                int(b, "units")?,
            );
            for i in 0..b.num_rows() {
                rows.push(FileRow {
                    file: s(&file, i),
                    name: name.value(i).to_owned(),
                    project: project.value(i),
                    nowhere: nowhere.value(i),
                    ns: ns.value(i),
                    est_ns: est.value(i),
                    samples: samples.value(i),
                    units: units.value(i),
                });
            }
        }
        rows.sort_by_key(|n| std::cmp::Reverse(n.ns));
        d.files.insert(phase, rows);
    }
    for b in &join(lines).await? {
        let (phase, file, part, function) = (
            text(b, "phase")?,
            text(b, "file")?,
            text(b, "part")?,
            text(b, "function")?,
        );
        let (function_name, function_line, function_units) = (
            text(b, "function_name")?,
            int(b, "function_line")?,
            int(b, "function_units")?,
        );
        let (line, line_text) = (int(b, "line")?, text(b, "text")?);
        let (ns, est, samples, units) = (
            int(b, "ns")?,
            int(b, "est_ns")?,
            int(b, "samples")?,
            int(b, "units")?,
        );
        for i in 0..b.num_rows() {
            d.lines
                .entry((phase.value(i).to_owned(), file.value(i).to_owned()))
                .or_default()
                .push(LineRow {
                    part: part.value(i).to_owned(),
                    function: s(&function, i),
                    function_name: s(&function_name, i),
                    function_line: n(&function_line, i),
                    function_units: function_units.value(i),
                    line: n(&line, i),
                    text: s(&line_text, i),
                    ns: ns.value(i),
                    est_ns: est.value(i),
                    samples: samples.value(i),
                    units: units.value(i),
                });
        }
    }
    for b in &join(whole).await? {
        let (pass, ns) = (text(b, "pass")?, int(b, "ns")?);
        for i in 0..b.num_rows() {
            d.whole.push((pass.value(i).to_owned(), ns.value(i)));
        }
    }
    for b in &join(pipeline).await? {
        let (pass, parent, name) = (text(b, "pass")?, text(b, "parent")?, text(b, "name")?);
        for i in 0..b.num_rows() {
            d.pipeline.push(PassRow {
                pass: pass.value(i).to_owned(),
                parent: s(&parent, i),
                name: name.value(i).to_owned(),
            });
        }
    }
    if let Some(h) = includes {
        for b in &join(h).await? {
            let (node, parent, file, name, project, ns) = (
                int(b, "node")?,
                int(b, "parent")?,
                text(b, "file")?,
                text(b, "name")?,
                flag(b, "project")?,
                int(b, "incl_ns")?,
            );
            for i in 0..b.num_rows() {
                d.includes.push(IncludeRow {
                    node: node.value(i),
                    parent: n(&parent, i),
                    file: file.value(i).to_owned(),
                    name: name.value(i).to_owned(),
                    project: project.value(i),
                    ns: ns.value(i),
                });
            }
        }
    }
    Ok(d)
}

fn column(b: &RecordBatch, name: &str, to: &DataType) -> Result<ArrayRef> {
    let c = b
        .column_by_name(name)
        .with_context(|| format!("no column {name}"))?;
    Ok(cast(c, to)?)
}

fn text(b: &RecordBatch, name: &str) -> Result<StringArray> {
    Ok(column(b, name, &DataType::Utf8)?.as_string::<i32>().clone())
}

fn int(b: &RecordBatch, name: &str) -> Result<Int64Array> {
    Ok(column(b, name, &DataType::Int64)?
        .as_primitive::<Int64Type>()
        .clone())
}

fn flag(b: &RecordBatch, name: &str) -> Result<BooleanArray> {
    Ok(column(b, name, &DataType::Boolean)?.as_boolean().clone())
}

fn s(a: &StringArray, i: usize) -> Option<String> {
    a.is_valid(i).then(|| a.value(i).to_owned())
}

fn n(a: &Int64Array, i: usize) -> Option<i64> {
    a.is_valid(i).then(|| a.value(i))
}

// ---- As answered ----

/// The nodes as JSON, with what each kind of node is: as gnumonic serve
/// answers.
pub fn json(nodes: &[Node]) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Answer<'a> {
        nodes: &'a [Node],
        what: HashMap<&'static str, &'static str>,
    }
    Ok(serde_json::to_vec(&Answer {
        nodes,
        what: WHAT.iter().copied().collect(),
    })?)
}

fn schema() -> SchemaRef {
    let text = |name: &str| Field::new(name, DataType::Utf8, true);
    let int = |name: &str| Field::new(name, DataType::Int64, true);
    let flag = |name: &str| Field::new(name, DataType::Boolean, false);
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        text("parent"),
        Field::new("ord", DataType::UInt32, false),
        Field::new("label", DataType::Utf8, false),
        Field::new("kind", DataType::Utf8, false),
        Field::new("what", DataType::Utf8, false),
        Field::new("ns", DataType::Int64, false),
        Field::new("est_ns", DataType::Int64, false),
        Field::new("samples", DataType::Int64, false),
        int("units"),
        text("file"),
        text("function"),
        int("line"),
        text("template"),
        text("pass"),
        text("gloss"),
        flag("code"),
        text("name"),
        flag("in_order"),
        flag("more"),
        int("count"),
        int("front_ns"),
        int("back_ns"),
    ]))
}

fn batch(nodes: &[Node]) -> Result<RecordBatch> {
    let texts = |f: fn(&Node) -> Option<&str>| {
        let mut b = StringBuilder::new();
        for n in nodes {
            b.append_option(f(n));
        }
        Arc::new(b.finish()) as ArrayRef
    };
    let ints = |f: fn(&Node) -> Option<i64>| {
        let mut b = Int64Builder::new();
        for n in nodes {
            b.append_option(f(n));
        }
        Arc::new(b.finish()) as ArrayRef
    };
    let flags = |f: fn(&Node) -> bool| {
        let mut b = BooleanBuilder::new();
        for n in nodes {
            b.append_value(f(n));
        }
        Arc::new(b.finish()) as ArrayRef
    };
    let mut ord = UInt32Builder::new();
    for n in nodes {
        ord.append_value(n.ord);
    }
    Ok(RecordBatch::try_new(
        schema(),
        vec![
            texts(|n| Some(&n.id)),
            texts(|n| n.parent.as_deref()),
            Arc::new(ord.finish()),
            texts(|n| Some(&n.label)),
            texts(|n| Some(n.kind)),
            texts(|n| Some(&n.what)),
            ints(|n| Some(n.ns)),
            ints(|n| Some(n.est_ns)),
            ints(|n| Some(n.samples)),
            ints(|n| n.units),
            texts(|n| n.file.as_deref()),
            texts(|n| n.function.as_deref()),
            ints(|n| n.line),
            texts(|n| n.template.as_deref()),
            texts(|n| n.pass.as_deref()),
            texts(|n| n.gloss.as_deref()),
            flags(|n| n.code),
            texts(|n| n.name.as_deref()),
            flags(|n| n.in_order),
            flags(|n| n.more),
            ints(|n| n.count),
            ints(|n| n.front_ns),
            ints(|n| n.back_ns),
        ],
    )?)
}

// ---- In SQL: flame_tree(run, below, depth, least) ----

pub struct FlameTree {
    pub flames: Arc<Flames>,
    pub of: Of,
}

impl fmt::Debug for FlameTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.of {
            Of::Compile => "flame_tree",
            Of::Requests => "request_tree",
        })
    }
}

fn plan_error(e: impl fmt::Display) -> DataFusionError {
    DataFusionError::Plan(format!("tree: {e}"))
}

impl TableFunctionImpl for FlameTree {
    fn call_with_args(
        &self,
        args: TableFunctionArgs,
    ) -> datafusion::error::Result<Arc<dyn TableProvider>> {
        let all = args.exprs();
        // The tree of requests is of all runs: no run.
        let exprs: Vec<Expr> = match self.of {
            Of::Compile => all.to_vec(),
            Of::Requests => {
                std::iter::once(Expr::Literal(ScalarValue::Utf8(Some(String::new())), None))
                    .chain(all.iter().cloned())
                    .collect()
            }
        };
        if exprs.len() != 4 {
            return Err(plan_error(match self.of {
                Of::Compile => "flame_tree(run, below, depth, least)",
                Of::Requests => "request_tree(below, depth, least)",
            }));
        }
        let value = |i: usize| -> datafusion::error::Result<ScalarValue> {
            match &exprs[i] {
                Expr::Literal(v, _) => Ok(v.clone()),
                e => Err(plan_error(format!("{e} is not a value"))),
            }
        };
        let text = |v: ScalarValue| -> datafusion::error::Result<String> {
            if v.is_null() {
                return Ok(String::new());
            }
            match v.cast_to(&DataType::Utf8)? {
                ScalarValue::Utf8(Some(s)) => Ok(s),
                _ => Ok(String::new()),
            }
        };
        let number = |v: ScalarValue| -> datafusion::error::Result<Option<f64>> {
            if v.is_null() {
                return Ok(None);
            }
            match v.cast_to(&DataType::Float64)? {
                ScalarValue::Float64(x) => Ok(x),
                _ => Ok(None),
            }
        };
        let ask = Ask {
            of: self.of,
            run: text(value(0)?)?,
            below: text(value(1)?)?,
            depth: number(value(2)?)?.map(|d| d.max(0.0) as u32),
            least: number(value(3)?)?.unwrap_or(0.0),
        };
        if !ask.run.is_empty() && ask.run.parse::<i64>().is_err() {
            return Err(plan_error(format!("no run {}", ask.run)));
        }
        Ok(Arc::new(TreeTable {
            flames: Arc::clone(&self.flames),
            ask,
        }))
    }
}

#[derive(Debug)]
struct TreeTable {
    flames: Arc<Flames>,
    ask: Ask,
}

impl fmt::Debug for Flames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Flames")
    }
}

#[async_trait::async_trait]
impl TableProvider for TreeTable {
    fn schema(&self) -> SchemaRef {
        schema()
    }

    fn table_type(&self) -> TableType {
        TableType::Temporary
    }

    async fn scan(
        &self,
        state: &dyn Session,
        projection: Option<&[usize]>,
        filters: &[Expr],
        limit: Option<usize>,
    ) -> datafusion::error::Result<Arc<dyn ExecutionPlan>> {
        let session = state
            .as_any()
            .downcast_ref::<SessionState>()
            .ok_or_else(|| DataFusionError::Internal("flame_tree: no session".into()))?;
        let ctx = SessionContext::new_with_state(session.clone());
        let nodes = self
            .flames
            .tree(&ctx, &self.ask)
            .await
            .map_err(|e| DataFusionError::External(e.into()))?;
        let batch = batch(&nodes).map_err(|e| DataFusionError::External(e.into()))?;
        let table = MemTable::try_new(schema(), vec![vec![batch]])?;
        table.scan(state, projection, filters, limit).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances_take_their_arguments_where_the_name_leaves_them_out() {
        assert_eq!(instance_name(Some("f<...>::g"), Some("int")), "f<int>::g");
        assert_eq!(instance_name(Some("f"), Some("int")), "f<int>");
        assert_eq!(instance_name(Some("f"), None), "f");
    }

    #[test]
    fn items_go_into_a_list_after_the_kinds_of_work() {
        let mut kids = vec![
            node("a/x".into(), "x", "header", "file_front", 5),
            node("a/p".into(), "p", "part", "preprocessing", 3),
            node("a/~outside".into(), "o", "list", "outside_files_front", 2),
        ];
        kids[0].list_of = "files of the project";
        listed_of("a", &mut kids);
        let ids: Vec<&str> = kids.iter().map(|k| k.id.as_str()).collect();
        assert_eq!(ids, ["a/p", "a/~items", "a/~outside"]);
        assert_eq!(kids[1].label, "files of the project");
        assert_eq!(kids[1].ns, 5);
    }

    #[test]
    fn asks_read_from_a_query() {
        let p = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let ask = Ask::of(
            Of::Compile,
            &[
                p("run", "3"),
                p("below", "front"),
                p("depth", "1"),
                p("least", "0.01"),
            ],
        )
        .unwrap();
        assert_eq!(
            ask,
            Ask {
                of: Of::Compile,
                run: "3".into(),
                below: "front".into(),
                depth: Some(1),
                least: 0.01
            }
        );
        assert!(Ask::of(Of::Compile, &[p("run", "x")]).is_err());
    }
}
