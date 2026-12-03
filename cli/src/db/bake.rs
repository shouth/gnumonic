// SPDX-License-Identifier: Apache-2.0
//
// A report without a server, to read in a browser alone: the answers of
// the pages' named queries, asked ahead and kept in the page, which reads
// them as served pages ask. What is asked is a policy of its own, not of the
// queries: the overview, of the whole build, with the largest items of its
// tree; and of each list the largest rows. Pages of one unit, header,
// function... are for `gnumonic serve`.

use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result};

use super::query::{Db, ipc};

/// How much is baked.
pub struct Policy {
    /// Of each list, the rows kept, the largest first.
    pub rows: usize,
    /// Of the overview's tree, the items (files, functions, lines,
    /// instances...) kept: those at least this part of the whole.
    pub tree_least: f64,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            rows: 100,
            tree_least: 0.001,
        }
    }
}

/// A question to ask: a named query with its parameters.
struct Ask {
    name: &'static str,
    params: Vec<(String, String)>,
}

fn ask(name: &'static str, params: &[(&str, &str)]) -> Ask {
    Ask {
        name,
        params: params
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    }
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

/// What is asked: the overview, and the lists (see bake).
fn asks() -> Vec<Ask> {
    let all = [("run", "")];
    vec![
        ask("build", &[]),
        ask("runs", &[]),
        ask("compilers", &[]),
        ask("unmeasured", &[]),
        ask("changed_files", &[]),
        ask("scope", &[]),
        ask("pass_tree", &[]),
        ask("timevars", &all),
    ]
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
    let asks = asks();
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
    // The lists, their largest rows in their first order: JSON, as served.
    let lists = super::lists::Lists::default();
    let first = super::lists::Ask {
        limit: policy.rows,
        ..Default::default()
    };
    let first_list = all.len();
    for (at, name) in (first_list..).zip(super::lists::names()) {
        all.push((
            at,
            format!("list/{name}"),
            gzip(&lists.answer(db, name, &first)?)?,
        ));
    }
    // The overview's tree, its largest items: JSON, as served.
    let tree = db.flame(&super::flame::Ask {
        least: policy.tree_least,
        ..Default::default()
    })?;
    all.push((
        all.len(),
        "tree/compile".to_owned(),
        gzip(&super::flame::json(&tree)?)?,
    ));
    // The map of includes, laid out: JSON, as served.
    all.push((
        all.len(),
        "map/includes".to_owned(),
        gzip(&super::includes::Includes::default().answer(db, "", None)?)?,
    ));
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
}
