// SPDX-License-Identifier: Apache-2.0
//
// The lists of the report's pages, as the page shows them: of a list's rows
// (a named query's, asked once), those a search and a choice of where their
// files were found keep, in an order, a window of them at a time; and the
// tree of where the files were found, with how many rows and how much time
// each part has, to choose by. The page draws what it is given; a list of
// 155,000 functions is not sent whole.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use datafusion::arrow::array::{Array, ArrayRef, AsArray, RecordBatch, UInt32Array};
use datafusion::arrow::compute::{cast, concat_batches, take};
use datafusion::arrow::datatypes::{DataType, Field, Float64Type, Schema};
use serde::Serialize;

use super::query::Db;

/// What a list is sorted by: the sum of numeric columns, or a text column.
#[derive(Clone, Copy)]
enum Key {
    Sum(&'static [&'static str]),
    Text(&'static str),
}

/// A list: its rows (a named query's), what of them it has, and what it can
/// be searched, filtered and sorted by.
struct Spec {
    name: &'static str,
    query: &'static str,
    /// Only the rows where this boolean column is true.
    only: Option<&'static str>,
    /// Only the rows where the sum of these columns is more than nothing.
    some: &'static [&'static str],
    /// The text columns a search looks in.
    search: &'static [&'static str],
    /// The column with a row's file (its id as text), to filter by where it
    /// was found; and what the tree of that sums (a measure in which rows do
    /// not overlap).
    file: Option<&'static str>,
    measure: &'static [&'static str],
    /// The orders, by the column the page names; the first is the default.
    keys: &'static [(&'static str, Key)],
}

/// A function's own time: parsing its body and optimizing it.
const PARSE_PASSES: &[&str] = &["parse_ns", "passes_ns"];

/// A header's own time: reading it, parsing it and optimizing its functions.
const HEADER_OWN: &[&str] = &["preprocess_ns", "parse_ns", "passes_ns"];

const SPECS: &[Spec] = &[
    Spec {
        name: "units",
        query: "units",
        only: Some("in_report"),
        some: &[],
        search: &["name"],
        file: None,
        measure: &[],
        keys: &[
            ("wall", Key::Sum(&["wall_ns"])),
            ("name", Key::Text("name")),
            ("share", Key::Sum(&["share_ns"])),
            ("rss", Key::Sum(&["peak_rss_bytes"])),
        ],
    },
    Spec {
        name: "functions",
        query: "functions",
        only: None,
        some: &[],
        search: &["name"],
        file: Some("file"),
        measure: PARSE_PASSES,
        keys: &[
            ("itself", Key::Sum(PARSE_PASSES)),
            ("name", Key::Text("name")),
            ("units", Key::Sum(&["units"])),
        ],
    },
    Spec {
        name: "functions_code",
        query: "functions",
        only: None,
        some: &["insns", "inlined_insns"],
        search: &["name"],
        file: Some("file"),
        measure: &["insns"],
        keys: &[
            ("code", Key::Sum(&["insns", "inlined_insns"])),
            ("name", Key::Text("name")),
            ("own", Key::Sum(&["insns"])),
            ("units", Key::Sum(&["code_units"])),
            ("inlined", Key::Sum(&["inlined_insns"])),
            ("copies", Key::Sum(&["inlined_copies"])),
            ("into", Key::Sum(&["inlined_units"])),
        ],
    },
    Spec {
        name: "templates",
        query: "templates",
        only: None,
        some: &[],
        search: &["name"],
        file: Some("file"),
        measure: &["self_est_ns"],
        keys: &[
            ("own", Key::Sum(&["self_est_ns", "passes_ns"])),
            ("name", Key::Text("name")),
            ("instances", Key::Sum(&["instances"])),
            ("units", Key::Sum(&["units"])),
        ],
    },
    Spec {
        name: "headers",
        query: "headers",
        only: None,
        some: &[],
        search: &["path", "spelled"],
        file: Some("file"),
        measure: HEADER_OWN,
        keys: &[
            ("own", Key::Sum(HEADER_OWN)),
            ("name", Key::Text("path")),
            ("units", Key::Sum(&["units"])),
        ],
    },
    Spec {
        name: "request_lines",
        query: "request_lines",
        only: None,
        some: &[],
        search: &["path", "text", "function"],
        file: Some("file"),
        measure: &["parse_ns", "passes_ns"],
        keys: &[
            ("brings", Key::Sum(&["parse_ns", "passes_ns"])),
            ("name", Key::Text("path")),
            ("units", Key::Sum(&["units"])),
        ],
    },
    Spec {
        name: "passes",
        query: "passes",
        only: None,
        some: &[],
        search: &["name", "within"],
        file: None,
        measure: &[],
        keys: &[
            ("self", Key::Sum(&["self_ns"])),
            ("name", Key::Text("name")),
            ("incl", Key::Sum(&["incl_ns"])),
            ("count", Key::Sum(&["count"])),
        ],
    },
];

/// The names of the lists.
pub fn names() -> impl Iterator<Item = &'static str> {
    SPECS.iter().map(|s| s.name)
}

/// What the page asks of a list.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    /// The order's column, and whether ascending; the list's default when
    /// none.
    pub sort: Option<String>,
    pub asc: bool,
    /// What the rows' text has, in any case.
    pub search: String,
    /// Where files were found, taken in and left out (keys of the tree of
    /// files): a row goes by the nearest above its file that is chosen.
    pub taken: Vec<String>,
    pub left: Vec<String>,
    /// The window of the rows kept, in the order.
    pub offset: usize,
    pub limit: usize,
}

impl Ask {
    /// Of a URL's query.
    pub fn of(params: &[(String, String)]) -> Ask {
        let mut ask = Ask {
            limit: 200,
            ..Ask::default()
        };
        for (k, v) in params {
            match k.as_str() {
                "sort" if !v.is_empty() => ask.sort = Some(v.clone()),
                "asc" => ask.asc = v == "1",
                "q" => ask.search = v.clone(),
                "in" => ask.taken.push(v.clone()),
                "out" => ask.left.push(v.clone()),
                "offset" => ask.offset = v.parse().unwrap_or(0),
                "limit" => ask.limit = v.parse::<usize>().unwrap_or(200).min(1000),
                _ => {}
            }
        }
        ask
    }
}

/// A list's rows once asked, and what each is sorted and searched by.
struct Data {
    batch: RecordBatch,
    /// Of each row, by the order's column: a number or a text.
    numbers: HashMap<&'static str, Vec<f64>>,
    texts: HashMap<&'static str, Vec<String>>,
    /// What a search looks in, lower case.
    searched: Vec<String>,
    /// The keys of where its file was found, from the group down to it.
    chains: Vec<Option<Arc<Chain>>>,
    measure: Vec<f64>,
}

/// The lists asked so far, of a session's database whose data does not
/// change while it is served.
#[derive(Default)]
pub struct Lists {
    asked: Mutex<HashMap<&'static str, Arc<Data>>>,
    groups: Mutex<Option<Arc<Groups>>>,
}

impl Lists {
    fn spec(name: &str) -> Result<&'static Spec> {
        SPECS
            .iter()
            .find(|s| s.name == name)
            .with_context(|| format!("no list {name}"))
    }

    fn data(&self, db: &Db, spec: &'static Spec) -> Result<Arc<Data>> {
        if let Some(d) = self.asked.lock().unwrap().get(spec.name) {
            return Ok(d.clone());
        }
        let groups = match spec.file {
            Some(_) => Some(self.groups(db)?),
            None => None,
        };
        let data = Arc::new(data(db, spec, groups.as_deref())?);
        self.asked.lock().unwrap().insert(spec.name, data.clone());
        Ok(data)
    }

    fn groups(&self, db: &Db) -> Result<Arc<Groups>> {
        if let Some(g) = self.groups.lock().unwrap().as_ref() {
            return Ok(g.clone());
        }
        let g = Arc::new(Groups::of(db)?);
        *self.groups.lock().unwrap() = Some(g.clone());
        Ok(g)
    }

    /// Every list asked, for the pages to have them at once.
    pub fn warm(&self, db: &Db) {
        for spec in SPECS {
            let _ = self.data(db, spec);
        }
        if let Some(spec) = SPECS.iter().find(|s| s.file.is_some()) {
            let _ = self.files(db, spec.name);
        }
    }

    /// The rows the page asks for, as JSON: `total` the list's rows,
    /// `matched` those the search and filter keep, `max` the largest of each
    /// numeric order over all rows (the scale of its bars), `rows` the window.
    pub fn answer(&self, db: &Db, name: &str, ask: &Ask) -> Result<Vec<u8>> {
        let spec = Lists::spec(name)?;
        let data = self.data(db, spec)?;
        let key = match &ask.sort {
            Some(s) => spec
                .keys
                .iter()
                .find(|(k, _)| k == s)
                .with_context(|| format!("no order {s} of {name}"))?,
            None => &spec.keys[0],
        };
        let needle = ask.search.to_lowercase();
        let filter = Choice::of(&ask.taken, &ask.left);
        let mut rows: Vec<usize> = (0..data.batch.num_rows())
            .filter(|&r| needle.is_empty() || data.searched[r].contains(&needle))
            .filter(|&r| filter.keeps(data.chains[r].as_deref()))
            .collect();
        match key.1 {
            Key::Sum(_) => {
                let v = &data.numbers[key.0];
                rows.sort_by(|&a, &b| v[a].total_cmp(&v[b]).then(a.cmp(&b)));
            }
            Key::Text(_) => {
                let v = &data.texts[key.0];
                rows.sort_by(|&a, &b| v[a].cmp(&v[b]).then(a.cmp(&b)));
            }
        }
        // Descending, the largest first; ties as they come.
        if !ask.asc {
            rows.reverse();
        }
        let window: Vec<u32> = rows
            .iter()
            .skip(ask.offset)
            .take(ask.limit)
            .map(|&r| r as u32)
            .collect();
        // By name: the same answer, the same bytes.
        let max: std::collections::BTreeMap<&str, f64> = data
            .numbers
            .iter()
            .map(|(k, v)| (*k, v.iter().copied().fold(0.0, f64::max)))
            .collect();
        let mut out = format!(
            "{{\"total\":{},\"matched\":{},\"max\":{},\"rows\":",
            data.batch.num_rows(),
            rows.len(),
            serde_json::to_string(&max)?
        )
        .into_bytes();
        json_rows(&data.batch, &window, &mut out)?;
        out.push(b'}');
        Ok(out)
    }

    /// The tree of where the list's files were found, as JSON.
    pub fn files(&self, db: &Db, name: &str) -> Result<Vec<u8>> {
        let spec = Lists::spec(name)?;
        if spec.file.is_none() {
            bail!("the list {name} is not of files");
        }
        let data = self.data(db, spec)?;
        let groups = self.groups(db)?;
        Ok(serde_json::to_vec(&tree(&data, &groups))?)
    }
}

/// The rows of a batch, by index, as a JSON array of objects (nulls told).
fn json_rows(batch: &RecordBatch, rows: &[u32], out: &mut Vec<u8>) -> Result<()> {
    if rows.is_empty() {
        out.extend_from_slice(b"[]");
        return Ok(());
    }
    let indices = UInt32Array::from(rows.to_vec());
    let columns = batch
        .columns()
        .iter()
        .map(|c| take(c.as_ref(), &indices, None))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let picked = RecordBatch::try_new(batch.schema(), columns)?;
    let mut writer = datafusion::arrow::json::WriterBuilder::new()
        .with_explicit_nulls(true)
        .build::<_, datafusion::arrow::json::writer::JsonArray>(out);
    writer.write(&picked)?;
    writer.finish()?;
    Ok(())
}

/// A batch of plain types: text as Utf8, which JSON writes.
fn plain(rows: super::query::Rows) -> Result<RecordBatch> {
    let fields: Vec<Field> = rows
        .schema
        .fields()
        .iter()
        .map(|f| {
            let t = match f.data_type() {
                DataType::Utf8View | DataType::LargeUtf8 => DataType::Utf8,
                t => t.clone(),
            };
            Field::new(f.name(), t, true)
        })
        .collect();
    let schema = Arc::new(Schema::new(fields));
    let batches = rows
        .batches
        .iter()
        .map(|b| {
            let columns = b
                .columns()
                .iter()
                .zip(schema.fields())
                .map(|(c, f)| cast(c, f.data_type()))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(RecordBatch::try_new(schema.clone(), columns)?)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(concat_batches(&schema, &batches)?)
}

fn column<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a ArrayRef> {
    batch
        .column_by_name(name)
        .with_context(|| format!("no column {name}"))
}

/// A numeric column as numbers, nulls as 0.
fn numbers(batch: &RecordBatch, name: &str) -> Result<Vec<f64>> {
    let c = cast(column(batch, name)?, &DataType::Float64)?;
    let c = c.as_primitive::<Float64Type>();
    Ok((0..c.len())
        .map(|i| if c.is_valid(i) { c.value(i) } else { 0.0 })
        .collect())
}

/// A text column, nulls as "".
fn texts(batch: &RecordBatch, name: &str) -> Result<Vec<String>> {
    let c = cast(column(batch, name)?, &DataType::Utf8)?;
    let c = c.as_string::<i32>();
    Ok((0..c.len())
        .map(|i| {
            if c.is_valid(i) {
                c.value(i).to_owned()
            } else {
                String::new()
            }
        })
        .collect())
}

fn summed(batch: &RecordBatch, columns: &[&str]) -> Result<Vec<f64>> {
    let mut out = vec![0.0; batch.num_rows()];
    for c in columns {
        for (o, v) in out.iter_mut().zip(numbers(batch, c)?) {
            *o += v;
        }
    }
    Ok(out)
}

fn data(db: &Db, spec: &Spec, groups: Option<&Groups>) -> Result<Data> {
    let mut batch = plain(db.shaped(spec.query, &[])?)?;
    // The rows the list has.
    let mut keep: Vec<u32> = (0..batch.num_rows() as u32).collect();
    if let Some(only) = spec.only {
        let c = column(&batch, only)?.as_boolean().clone();
        keep.retain(|&r| c.is_valid(r as usize) && c.value(r as usize));
    }
    if !spec.some.is_empty() {
        let s = summed(&batch, spec.some)?;
        keep.retain(|&r| s[r as usize] > 0.0);
    }
    if keep.len() != batch.num_rows() {
        let indices = UInt32Array::from(keep);
        let columns = batch
            .columns()
            .iter()
            .map(|c| take(c.as_ref(), &indices, None))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        batch = RecordBatch::try_new(batch.schema(), columns)?;
    }
    let mut numbers_of = HashMap::new();
    let mut texts_of = HashMap::new();
    for &(id, key) in spec.keys {
        match key {
            Key::Sum(columns) => {
                numbers_of.insert(id, summed(&batch, columns)?);
            }
            Key::Text(c) => {
                texts_of.insert(id, texts(&batch, c)?);
            }
        }
    }
    let mut searched = vec![String::new(); batch.num_rows()];
    for c in spec.search {
        for (s, t) in searched.iter_mut().zip(texts(&batch, c)?) {
            s.push_str(&t.to_lowercase());
            s.push('\n');
        }
    }
    let chains = match (spec.file, groups) {
        (Some(c), Some(groups)) => {
            let mut known: HashMap<String, Option<Arc<Chain>>> = HashMap::new();
            texts(&batch, c)?
                .into_iter()
                .map(|f| {
                    known
                        .entry(f.clone())
                        .or_insert_with(|| groups.chain(&f).map(Arc::new))
                        .clone()
                })
                .collect()
        }
        _ => vec![None; batch.num_rows()],
    };
    let measure = summed(&batch, spec.measure)?;
    Ok(Data {
        batch,
        numbers: numbers_of,
        texts: texts_of,
        searched,
        chains,
        measure,
    })
}

/// Where the preprocessor found the files (files.found_in): the groups,
/// searched directories by name, then beside the sources and the system's.
struct Groups {
    names: Vec<(String, bool)>,
    files: HashMap<String, (usize, String, String)>,
}

const BESIDE: &str = "beside the sources";
const SYSTEM: &str = "system";
const BESIDE_KEY: &str = ":beside";
const SYSTEM_KEY: &str = ":system";

/// The keys from a file's group down to it, and the labels of the levels
/// below the group.
struct Chain {
    group: usize,
    keys: Vec<String>,
    parts: Vec<String>,
}

impl Groups {
    fn of(db: &Db) -> Result<Groups> {
        let batch = plain(db.shaped("file_groups", &[])?)?;
        let file = texts(&batch, "file")?;
        let path = texts(&batch, "path")?;
        let found = column(&batch, "found_in")?;
        let found_in: Vec<Option<String>> = {
            let c = cast(found, &DataType::Utf8)?;
            let c = c.as_string::<i32>();
            (0..c.len())
                .map(|i| c.is_valid(i).then(|| c.value(i).to_owned()))
                .collect()
        };
        let system = column(&batch, "found_system")?.as_boolean().clone();
        let mut dirs: Vec<String> = (0..file.len())
            .filter(|&i| !system.value(i))
            .filter_map(|i| found_in[i].clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        dirs.sort();
        let mut names: Vec<(String, bool)> = dirs.iter().map(|d| (d.clone(), false)).collect();
        let index: HashMap<&String, usize> = dirs.iter().enumerate().map(|(i, d)| (d, i)).collect();
        let beside = found_in.iter().any(Option::is_none).then(|| {
            names.push((BESIDE.to_owned(), false));
            names.len() - 1
        });
        let systems = (0..file.len()).any(|i| system.value(i)).then(|| {
            names.push((SYSTEM.to_owned(), true));
            names.len() - 1
        });
        let mut files = HashMap::new();
        for i in 0..file.len() {
            let group = match (&found_in[i], system.value(i)) {
                (None, _) => beside,
                (Some(_), true) => systems,
                (Some(d), false) => index.get(d).copied(),
            };
            if let Some(g) = group {
                let under = found_in[i].clone().unwrap_or_default();
                files.insert(file[i].clone(), (g, under, path[i].clone()));
            }
        }
        Ok(Groups { names, files })
    }

    /// A key is a path as the report shows it, the same in other reports: of a
    /// searched directory, itself; of the groups beside the sources and of the
    /// system's, which are of no one directory, BESIDE_KEY and SYSTEM_KEY.
    fn chain(&self, file: &str) -> Option<Chain> {
        let (group, under, path) = self.files.get(file)?;
        let system = self.names[*group].1;
        let rel = match path.strip_prefix(&format!("{under}/")) {
            Some(rel) if !under.is_empty() => rel,
            _ => path.as_str(),
        };
        let mut parts: Vec<String> = Vec::new();
        if system && !under.is_empty() {
            parts.push(under.clone());
        }
        parts.extend(rel.split('/').filter(|p| !p.is_empty()).map(str::to_owned));
        let root = if system {
            SYSTEM_KEY.to_owned()
        } else if !under.is_empty() {
            under.clone()
        } else {
            BESIDE_KEY.to_owned()
        };
        // Below a searched directory, its path goes on; elsewhere paths start anew.
        let fresh = system || under.is_empty();
        let mut keys = vec![root];
        let mut at = if fresh { String::new() } else { under.clone() };
        for (i, p) in parts.iter().enumerate() {
            at = if i == 0 && fresh {
                p.clone()
            } else {
                format!("{at}/{p}")
            };
            keys.push(at.clone());
        }
        Some(Chain {
            group: *group,
            keys,
            parts,
        })
    }
}

/// What a filter has chosen: by key, taken in or left out.
struct Choice(HashMap<String, bool>);

impl Choice {
    fn of(taken: &[String], left: &[String]) -> Choice {
        let mut m = HashMap::new();
        for k in taken {
            m.insert(k.clone(), true);
        }
        for k in left {
            m.insert(k.clone(), false);
        }
        Choice(m)
    }

    /// With nothing taken in, all rows; else a row by the nearest chosen
    /// above its file, none.
    fn keeps(&self, chain: Option<&Chain>) -> bool {
        if !self.0.values().any(|&v| v) {
            return true;
        }
        let Some(chain) = chain else { return false };
        chain
            .keys
            .iter()
            .rev()
            .find_map(|k| self.0.get(k).copied())
            .unwrap_or(false)
    }
}

/// A group, a directory or a file, with what the rows of the list in it come
/// to; `above` the keys it is in.
#[derive(Serialize)]
struct Node {
    key: String,
    label: String,
    mono: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    file: bool,
    rows: usize,
    sum: f64,
    above: Vec<String>,
    children: Vec<Node>,
}

/// The name of a group of files, short enough for a line.
fn short_group(name: &str) -> String {
    if name.starts_with('/') {
        let parts: Vec<&str> = name.split('/').collect();
        format!("…/{}", parts[parts.len().saturating_sub(2)..].join("/"))
    } else {
        name.to_owned()
    }
}

fn group_title(name: &str, system: bool) -> String {
    if system {
        "Files the preprocessor found in system directories: the compiler's own, and those of -isystem".to_owned()
    } else if name == BESIDE {
        "Files the preprocessor found in no directory it searched: units' sources, and files beside them".to_owned()
    } else {
        format!("Files the preprocessor found in {name}, a directory it searched (-I)")
    }
}

/// The tree of where the list's files were found: groups in their order,
/// then what is in each, the largest first; a group or directory with one
/// directory in it as one line.
fn tree(data: &Data, groups: &Groups) -> Vec<Node> {
    // Arena of nodes by key, children by key, in the order first seen.
    let mut nodes: HashMap<String, Node> = HashMap::new();
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut roots: Vec<(usize, String)> = Vec::new();
    let mut above: HashMap<String, Vec<String>> = HashMap::new();
    for (r, chain) in data.chains.iter().enumerate() {
        let Some(chain) = chain else { continue };
        for (i, key) in chain.keys.iter().enumerate() {
            above
                .entry(key.clone())
                .or_insert_with(|| chain.keys[..i].to_vec());
            let n = nodes.entry(key.clone()).or_insert_with(|| {
                if i == 0 {
                    let (name, system) = &groups.names[chain.group];
                    roots.push((chain.group, key.clone()));
                    Node {
                        key: key.clone(),
                        label: short_group(name),
                        mono: !system && name != BESIDE,
                        title: Some(group_title(name, *system)),
                        file: false,
                        rows: 0,
                        sum: 0.0,
                        above: Vec::new(),
                        children: Vec::new(),
                    }
                } else {
                    children
                        .entry(chain.keys[i - 1].clone())
                        .or_default()
                        .push(key.clone());
                    Node {
                        key: key.clone(),
                        label: chain.parts[i - 1].clone(),
                        mono: true,
                        title: None,
                        file: i == chain.keys.len() - 1,
                        rows: 0,
                        sum: 0.0,
                        above: Vec::new(),
                        children: Vec::new(),
                    }
                }
            });
            n.rows += 1;
            n.sum += data.measure[r];
        }
    }
    fn build(
        key: &str,
        nodes: &mut HashMap<String, Node>,
        children: &HashMap<String, Vec<String>>,
        above: &HashMap<String, Vec<String>>,
    ) -> Node {
        let mut n = nodes.remove(key).expect("a node of the tree");
        let mut kids: Vec<Node> = children
            .get(key)
            .map(|c| c.iter().map(|k| build(k, nodes, children, above)).collect())
            .unwrap_or_default();
        // A group or directory with one directory in it is one line.
        while !n.file && kids.len() == 1 && !kids[0].file {
            let only = kids.remove(0);
            n.label = format!("{}/{}", n.label, only.label);
            n.key = only.key;
            kids = only.children;
        }
        kids.sort_by(|a, b| b.sum.total_cmp(&a.sum).then_with(|| a.label.cmp(&b.label)));
        n.above = above.get(&n.key).cloned().unwrap_or_default();
        n.children = kids;
        n
    }
    roots.sort_by_key(|(g, _)| *g);
    roots
        .iter()
        .map(|(_, k)| build(k, &mut nodes, &children, &above))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups() -> Groups {
        let mut files = HashMap::new();
        files.insert(
            "1".to_owned(),
            (0, "include".to_owned(), "include/a/x.h".to_owned()),
        );
        files.insert("2".to_owned(), (1, String::new(), "src/b.cc".to_owned()));
        files.insert(
            "3".to_owned(),
            (
                2,
                "/usr/include".to_owned(),
                "/usr/include/vector".to_owned(),
            ),
        );
        Groups {
            names: vec![
                ("include".to_owned(), false),
                (BESIDE.to_owned(), false),
                (SYSTEM.to_owned(), true),
            ],
            files,
        }
    }

    #[test]
    fn chains_go_from_the_group_to_the_file() {
        let g = groups();
        assert_eq!(
            g.chain("1").unwrap().keys,
            ["include", "include/a", "include/a/x.h"]
        );
        assert_eq!(g.chain("2").unwrap().keys, [":beside", "src", "src/b.cc"]);
        assert_eq!(
            g.chain("3").unwrap().keys,
            [":system", "/usr/include", "/usr/include/vector"]
        );
    }

    #[test]
    fn a_row_goes_by_the_nearest_chosen() {
        let g = groups();
        let x = g.chain("1").unwrap();
        let b = g.chain("2").unwrap();
        assert!(Choice::of(&[], &["include".into()]).keeps(Some(&x)));
        let c = Choice::of(&["include".into()], &["include/a/x.h".into()]);
        assert!(!c.keeps(Some(&x)));
        assert!(!c.keeps(Some(&b)));
        assert!(Choice::of(&[":beside".into()], &[]).keeps(Some(&b)));
    }
}
