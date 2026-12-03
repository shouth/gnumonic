// SPDX-License-Identifier: Apache-2.0
//
// A report without a server, to read in a browser alone: the answers of
// the pages' named queries, asked ahead and kept in the page, which reads
// them as served pages ask. What is asked is a policy of its own, not of the
// queries: the overview, of the whole build, with the largest files and
// lines of its tree opened; and of each list the largest rows. Pages of one
// unit, header, function... are for `gnumonic serve`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result};
use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, Int64Array, RecordBatch, StringArray, UInt32Array, new_null_array,
};
use datafusion::arrow::compute::{cast, concat_batches, take};
use datafusion::arrow::datatypes::{DataType, Field, Int64Type, Schema};

use super::query::{Db, Rows, ipc};

/// How much is baked.
pub struct Policy {
    /// Of each list, the rows kept, the largest first.
    pub rows: usize,
    /// Of the overview's tree: the files opened, the largest of each phase,
    /// and the lines in them.
    pub tree_files: usize,
    pub tree_lines: usize,
    /// The ways below a line kept, the largest first.
    pub ways: usize,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            rows: 100,
            tree_files: 30,
            tree_lines: 50,
            ways: 600,
        }
    }
}

/// A question to ask: a named query with its parameters, and whether its
/// answer is a tree of ways to cut.
struct Ask {
    name: &'static str,
    params: Vec<(String, String)>,
    /// A tree of ways, cut to its largest.
    cut: bool,
    /// A list, of which the largest rows are kept: by the sum of these columns.
    top: Option<&'static [&'static str]>,
}

fn ask(name: &'static str, params: &[(&str, &str)]) -> Ask {
    Ask {
        name,
        params: params
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        cut: false,
        top: None,
    }
}

fn cut(mut a: Ask) -> Ask {
    a.cut = true;
    a
}

fn top(mut a: Ask, by: &'static [&'static str]) -> Ask {
    a.top = Some(by);
    a
}

/// The key the page looks an answer up by: the name, and the parameters
/// sorted by name, as a URL's query has them.
pub fn key(name: &str, params: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = params.iter().collect();
    sorted.sort();
    let query: Vec<String> = sorted
        .iter()
        .map(|(k, v)| format!("{}={}", form(k), form(v)))
        .collect();
    if query.is_empty() {
        name.to_owned()
    } else {
        format!("{name}?{}", query.join("&"))
    }
}

/// As URLSearchParams writes a value.
fn form(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The ids of a query's first column, as text.
fn ids(db: &Db, sql: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for b in db.sql(sql)? {
        let c = cast(b.column(0), &DataType::Utf8)?;
        let c = c.as_string::<i32>();
        out.extend(
            (0..c.len())
                .filter(|&i| c.is_valid(i))
                .map(|i| c.value(i).to_owned()),
        );
    }
    Ok(out)
}

/// What is asked: the overview, with its tree's largest parts opened, and
/// the lists.
fn asks(db: &Db, p: &Policy) -> Result<Vec<Ask>> {
    let all = [("run", "")];
    let mut out = vec![
        ask("build", &[]),
        ask("runs", &[]),
        ask("compilers", &[]),
        ask("unmeasured", &[]),
        ask("changed_files", &[]),
        ask("scope", &[]),
        ask("file_groups", &[]),
        ask("list_sizes", &[]),
        top(ask("functions", &[]), &["front_ns", "passes_ns"]),
        top(ask("templates", &[]), &["own_est_ns", "passes_ns"]),
        top(ask("headers", &[]), &["front_ns", "passes_ns"]),
        top(ask("request_lines", &[]), &["front_ns", "back_ns"]),
        top(ask("passes", &[]), &["self_ns"]),
        ask("pass_tree", &[]),
        ask("phases", &all),
        ask("timevars", &all),
        ask("compile_parts", &all),
        ask("caused_files", &[("phase", "front"), ("run", "")]),
        ask("caused_files", &[("phase", "back"), ("run", "")]),
        ask("include_edges", &all),
        ask("include_edge_runs", &all),
        ask("include_files", &all),
        ask("whole_passes", &all),
    ];
    // The overview's tree: its largest files opened, and their largest lines.
    for phase in ["front", "back"] {
        let files = ids(
            db,
            &format!(
                "select file from caused where phase = '{phase}' and file is not null
                 group by file order by sum(ns) desc limit {}",
                p.tree_files
            ),
        )?;
        for f in &files {
            out.push(ask(
                "caused_in_file",
                &[("phase", phase), ("file", f), ("run", "")],
            ));
        }
        let lines = ids(
            db,
            &format!(
                "select cast(file as varchar) || ':' || cast(line as varchar) from caused
                 where phase = '{phase}' and part = 'request' and line is not null
                   and file in ({})
                 group by file, line order by sum(ns) desc limit {}",
                if files.is_empty() {
                    "null".to_owned()
                } else {
                    files.join(", ")
                },
                p.tree_lines
            ),
        )?;
        for fl in &lines {
            let (f, l) = fl.split_once(':').context("a line")?;
            out.push(cut(ask(
                "caused_at",
                &[("phase", phase), ("file", f), ("line", l), ("run", "")],
            )));
        }
    }
    Ok(out)
}

/// The `keep` rows of a list largest by the sum of the columns `by`, the
/// largest first.
fn largest(rows: Rows, keep: usize, by: &[&str]) -> Result<Rows> {
    if rows.batches.is_empty() {
        return Ok(rows);
    }
    let batch = concat_batches(&rows.schema, &rows.batches)?;
    let columns = by
        .iter()
        .map(|c| -> Result<ArrayRef> {
            let i = rows.schema.index_of(c)?;
            Ok(cast(batch.column(i), &DataType::Int64)?)
        })
        .collect::<Result<Vec<_>>>()?;
    let size = |r: usize| -> i64 {
        columns
            .iter()
            .map(|c| {
                let c = c.as_primitive::<Int64Type>();
                if c.is_valid(r) { c.value(r) } else { 0 }
            })
            .sum()
    };
    let mut order: Vec<u32> = (0..batch.num_rows() as u32).collect();
    order.sort_by_key(|&r| std::cmp::Reverse(size(r as usize)));
    order.truncate(keep);
    let batch = take_rows(&batch, &order)?;
    Ok(Rows {
        schema: rows.schema,
        batches: vec![batch],
    })
}

/// An answer: its question's place among those asked, its key, and its
/// gzipped Arrow IPC stream.
type Answer = (usize, String, Vec<u8>);

/// The answers, by key, gzipped Arrow IPC streams: asked on as many threads
/// as there are CPUs. `tick` is told of each answered.
pub fn bake(
    db: &Db,
    policy: &Policy,
    tick: &(dyn Fn(usize, usize) + Sync),
) -> Result<Vec<(String, Vec<u8>)>> {
    // What the questions ask of again and again, once.
    db.materialize(&[
        "scope_runs",
        "project_files",
        "file_names",
        "file_spelled",
        "caused",
    ])?;
    let asks = asks(db, policy)?;
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    // Not more: each question holds what it joins, and more take more memory
    // than they save time.
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(2);
    let results: Vec<Result<Vec<Answer>>> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| -> Result<Vec<Answer>> {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(a) = asks.get(i) else { break };
                        let rows = db
                            .named(a.name, &a.params)
                            .with_context(|| key(a.name, &a.params))?;
                        let rows = if a.cut {
                            cut_ways(rows, policy.ways)?
                        } else {
                            rows
                        };
                        let rows = match a.top {
                            Some(by) => largest(rows, policy.rows, by)?,
                            None => rows,
                        };
                        out.push((i, key(a.name, &a.params), gzip(&ipc(&rows)?)?));
                        tick(done.fetch_add(1, Ordering::Relaxed) + 1, asks.len());
                    }
                    Ok(out)
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().expect("a baking thread"))
            .collect()
    });
    let mut all = Vec::new();
    for r in results {
        all.extend(r?);
    }
    all.sort_by_key(|(i, _, _)| *i);
    // The same question asked twice is kept once.
    let mut seen = std::collections::HashSet::new();
    Ok(all
        .into_iter()
        .filter(|(_, k, _)| seen.insert(k.clone()))
        .map(|(_, k, v)| (k, v))
        .collect())
}

fn gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    let mut e = GzEncoder::new(Vec::with_capacity(bytes.len() / 4), Compression::best());
    e.write_all(bytes)?;
    Ok(e.finish()?)
}

/// A tree of ways (path, parent) cut to its `keep` largest, by the time of
/// each with all below it; under each way kept, those cut are one way of
/// their own (kind "others", name "N others") with all their time.
pub fn cut_ways(rows: Rows, keep: usize) -> Result<Rows> {
    if rows.batches.is_empty() {
        return Ok(rows);
    }
    // Plain types, in one batch.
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
    let batch = concat_batches(&schema, &batches)?;
    let n = batch.num_rows();
    if n <= keep {
        return Ok(Rows {
            schema,
            batches: vec![batch],
        });
    }
    let column = |name: &str| schema.index_of(name).ok().map(|i| batch.column(i).clone());
    let path = column("path").context("no path")?;
    let parent = column("parent").context("no parent")?;
    let (path, parent) = (path.as_string::<i32>(), parent.as_string::<i32>());
    let index: HashMap<&str, usize> = (0..n).map(|i| (path.value(i), i)).collect();
    let up: Vec<Option<usize>> = (0..n)
        .map(|i| {
            parent
                .is_valid(i)
                .then(|| index.get(parent.value(i)).copied())
                .flatten()
        })
        .collect();
    // The columns that add up, and those of which the most is told.
    let numeric: Vec<(usize, bool)> = schema
        .fields()
        .iter()
        .enumerate()
        .filter(|(_, f)| f.data_type() == &DataType::Int64)
        .map(|(i, f)| (i, f.name() == "units"))
        .collect();
    let values: Vec<Vec<i64>> = numeric
        .iter()
        .map(|&(i, _)| {
            let a = batch.column(i).as_primitive::<Int64Type>();
            (0..n)
                .map(|r| if a.is_valid(r) { a.value(r) } else { 0 })
                .collect()
        })
        .collect();
    // Each with all below it: children after their parents' totals are known
    // is not needed; sum up from the leaves by depth.
    let depth = {
        let mut d = vec![usize::MAX; n];
        fn of(i: usize, up: &[Option<usize>], d: &mut [usize]) -> usize {
            if d[i] != usize::MAX {
                return d[i];
            }
            let v = match up[i] {
                Some(p) if p != i => of(p, up, d) + 1,
                _ => 0,
            };
            d[i] = v;
            v
        }
        (0..n).for_each(|i| {
            of(i, &up, &mut d);
        });
        d
    };
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(depth[i]));
    let mut total: Vec<Vec<i64>> = values.clone();
    for &i in &order {
        if let Some(p) = up[i] {
            for (c, &(_, most)) in numeric.iter().enumerate() {
                total[c][p] = if most {
                    total[c][p].max(total[c][i])
                } else {
                    total[c][p] + total[c][i]
                };
            }
        }
    }
    // The time of a way with all below it: of its *_ns columns but est_ns.
    let timed: Vec<usize> = numeric
        .iter()
        .enumerate()
        .filter(|(_, (i, _))| {
            let name = schema.field(*i).name();
            name.ends_with("_ns") && name != "est_ns" || name == "ns"
        })
        .map(|(c, _)| c)
        .collect();
    let size = |i: usize| -> i64 { timed.iter().map(|&c| total[c][i]).sum() };
    let mut by_size: Vec<usize> = (0..n).collect();
    by_size.sort_by_key(|&i| (std::cmp::Reverse(size(i)), depth[i]));
    let mut kept = vec![false; n];
    let mut count = 0;
    for &i in &by_size {
        if count >= keep {
            break;
        }
        if up[i].is_none_or(|p| kept[p]) {
            kept[i] = true;
            count += 1;
        }
    }
    // Of each way kept (and the top), those cut below it together.
    let mut others: HashMap<Option<usize>, (usize, Vec<i64>)> = HashMap::new();
    for i in 0..n {
        if kept[i] || !up[i].is_none_or(|p| kept[p]) {
            continue;
        }
        let e = others
            .entry(up[i])
            .or_insert_with(|| (0, vec![0; numeric.len()]));
        e.0 += 1;
        for (c, &(_, most)) in numeric.iter().enumerate() {
            e.1[c] = if most {
                e.1[c].max(total[c][i])
            } else {
                e.1[c] + total[c][i]
            };
        }
    }
    let rows_kept: Vec<u32> = (0..n as u32).filter(|&i| kept[i as usize]).collect();
    let taken = take_rows(&batch, &rows_kept)?;
    // Of each way kept (or the top): how many below it are cut, and their columns.
    type Cut = (Option<usize>, (usize, Vec<i64>));
    let mut groups: Vec<Cut> = others.into_iter().collect();
    groups.sort_by_key(|(p, _)| *p);
    let m = groups.len();
    let columns = schema
        .fields()
        .iter()
        .enumerate()
        .map(|(i, f)| -> ArrayRef {
            let text = |v: Vec<Option<String>>| Arc::new(StringArray::from(v)) as ArrayRef;
            match f.name().as_str() {
                "path" => text(
                    groups
                        .iter()
                        .map(|(p, _)| Some(format!("{}~others", p.map_or("", |p| path.value(p)))))
                        .collect(),
                ),
                "parent" => text(
                    groups
                        .iter()
                        .map(|(p, _)| p.map(|p| path.value(p).to_owned()))
                        .collect(),
                ),
                "kind" => text(groups.iter().map(|_| Some("others".to_owned())).collect()),
                "name" => text(
                    groups
                        .iter()
                        .map(|(_, (k, _))| {
                            Some(format!("{k} other{}", if *k == 1 { "" } else { "s" }))
                        })
                        .collect(),
                ),
                _ => match numeric.iter().position(|&(c, _)| c == i) {
                    Some(c) => Arc::new(Int64Array::from(
                        groups.iter().map(|(_, (_, v))| v[c]).collect::<Vec<_>>(),
                    )),
                    None => new_null_array(f.data_type(), m),
                },
            }
        })
        .collect::<Vec<_>>();
    let synthetic = RecordBatch::try_new(schema.clone(), columns)?;
    let batch = concat_batches(&schema, &[taken, synthetic])?;
    Ok(Rows {
        schema,
        batches: vec![batch],
    })
}

fn take_rows(batch: &RecordBatch, rows: &[u32]) -> Result<RecordBatch> {
    let indices = UInt32Array::from(rows.to_vec());
    let columns = batch
        .columns()
        .iter()
        .map(|c| take(c.as_ref(), &indices, None))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(RecordBatch::try_new(batch.schema(), columns)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_sort_parameters() {
        let p = |v: &[(&str, &str)]| {
            v.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(key("build", &[]), "build");
        assert_eq!(
            key("caused_files", &p(&[("run", ""), ("phase", "front")])),
            "caused_files?phase=front&run="
        );
        assert_eq!(key("x", &p(&[("file", "-12")])), "x?file=-12");
    }

    #[test]
    fn cut_keeps_the_largest_ways_and_the_rest_together() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("path", DataType::Utf8, true),
            Field::new("parent", DataType::Utf8, true),
            Field::new("kind", DataType::Utf8, true),
            Field::new("name", DataType::Utf8, true),
            Field::new("ns", DataType::Int64, true),
            Field::new("units", DataType::Int64, true),
        ]));
        // a (10) has b (5) and c (1); d (2) at the top.
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(StringArray::from(vec!["a", "b", "c", "d"])),
                Arc::new(StringArray::from(vec![None, Some("a"), Some("a"), None])),
                Arc::new(StringArray::from(vec!["function"; 4])),
                Arc::new(StringArray::from(vec!["A", "B", "C", "D"])),
                Arc::new(Int64Array::from(vec![10, 5, 1, 2])),
                Arc::new(Int64Array::from(vec![3, 2, 1, 4])),
            ],
        )
        .unwrap();
        let cut = cut_ways(
            Rows {
                schema,
                batches: vec![batch],
            },
            2,
        )
        .unwrap();
        let b = &cut.batches[0];
        let paths: Vec<&str> = (0..b.num_rows())
            .map(|i| b.column(0).as_string::<i32>().value(i))
            .collect();
        assert_eq!(paths, ["a", "b", "~others", "a~others"]);
        let ns = b.column(4).as_primitive::<Int64Type>();
        // All the time is still there: 10 + 5 + 1 + 2.
        assert_eq!((0..b.num_rows()).map(|i| ns.value(i)).sum::<i64>(), 18);
        assert_eq!(b.column(3).as_string::<i32>().value(3), "1 other");
    }
}
