// SPDX-License-Identifier: Apache-2.0
//
// The include map as the page shows it: the project's files and the
// headers from outside where the project enters them, laid out in columns
// (sources first, then the project's headers by how deep they are
// included, headers from outside last) and in rows that cross few lines;
// each include with the units it is in and those in which it read the file,
// for the page to follow paths unit by unit. Of all the report's units or of
// one; or only the paths through one file (`around`).
//
// gnumonic serve answers it as /api/map/includes, JSON: the units of an
// include are a set of unit numbers, as base64 of 32-bit words (little
// endian), bit r of word r / 32 for unit r.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use base64::Engine;
use datafusion::arrow::array::{Array, AsArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Int64Type};
use serde::Serialize;

use super::query::Db;

type Bits = Vec<u32>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Source,
    Project,
    External,
}

#[derive(Clone, Debug)]
struct Node {
    file: String,
    name: String,
    spelled: Option<String>,
    kind: Kind,
    column: usize,
    value: i64,
    own: i64,
    optimization: i64,
    optimization_own: i64,
    preprocess: i64,
    preprocess_own: i64,
}

#[derive(Clone, Debug)]
struct Edge {
    id: i64,
    from: usize,
    to: usize,
    units: Bits,
    read: Bits,
}

#[derive(Debug)]
struct Map {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    columns: usize,
    /// Of the units' bits.
    words: usize,
}

/// The maps, of each unit asked (or all, ''), kept.
#[derive(Default)]
pub struct Includes {
    maps: Mutex<HashMap<String, Arc<Map>>>,
}

impl Includes {
    /// The map of a unit (or all, ''), or of the paths through a file
    /// (`around`) in it, as JSON; with no files where there are none.
    pub fn answer(&self, db: &Db, unit: &str, around: Option<&str>) -> Result<Vec<u8>> {
        if !unit.is_empty() && unit.parse::<i64>().is_err() {
            bail!("no unit {unit}");
        }
        let kept = self.maps.lock().unwrap().get(unit).cloned();
        let map = match kept {
            Some(map) => map,
            None => {
                let map = Arc::new(load(db, unit)?);
                let mut maps = self.maps.lock().unwrap();
                if maps.len() > 16 {
                    maps.clear();
                }
                maps.insert(unit.to_owned(), Arc::clone(&map));
                map
            }
        };
        let part;
        let shown = match around {
            None => &*map,
            Some(file) => match map.nodes.iter().position(|n| n.file == file) {
                Some(at) => {
                    part = around_of(&map, at);
                    &part
                }
                None => return json(None),
            },
        };
        json(Some(shown))
    }
}

/// Of the rows of a named query, a column as text, integers or flags.
fn texts(b: &datafusion::arrow::array::RecordBatch, name: &str) -> Result<Vec<Option<String>>> {
    let c = cast(
        b.column_by_name(name)
            .with_context(|| format!("no column {name}"))?,
        &DataType::Utf8,
    )?;
    let c = c.as_string::<i32>();
    Ok((0..c.len())
        .map(|i| c.is_valid(i).then(|| c.value(i).to_owned()))
        .collect())
}

fn ints(b: &datafusion::arrow::array::RecordBatch, name: &str) -> Result<Vec<i64>> {
    let c = cast(
        b.column_by_name(name)
            .with_context(|| format!("no column {name}"))?,
        &DataType::Int64,
    )?;
    let c = c.as_primitive::<Int64Type>();
    Ok((0..c.len())
        .map(|i| if c.is_valid(i) { c.value(i) } else { 0 })
        .collect())
}

fn flags(b: &datafusion::arrow::array::RecordBatch, name: &str) -> Result<Vec<bool>> {
    let c = cast(
        b.column_by_name(name)
            .with_context(|| format!("no column {name}"))?,
        &DataType::Boolean,
    )?;
    let c = c.as_boolean();
    Ok((0..c.len()).map(|i| c.is_valid(i) && c.value(i)).collect())
}

fn load(db: &Db, unit: &str) -> Result<Map> {
    let params = [("unit".to_owned(), unit.to_owned())];
    let edge_rows = db.shaped("include_edges", &params)?;
    let unit_rows = db.shaped("include_edge_units", &params)?;
    let file_rows = db.shaped("include_files", &params)?;

    struct Info {
        name: String,
        spelled: Option<String>,
        source: bool,
        value: i64,
        own: i64,
        optimization: i64,
        optimization_own: i64,
        preprocess: i64,
        preprocess_own: i64,
    }
    let mut info: HashMap<String, Info> = HashMap::new();
    for b in &file_rows.batches {
        let (file, name, spelled, source) = (
            texts(b, "file")?,
            texts(b, "name")?,
            texts(b, "spelled")?,
            flags(b, "source")?,
        );
        let (value, own, optimization, optimization_own) = (
            ints(b, "value")?,
            ints(b, "own")?,
            ints(b, "optimization")?,
            ints(b, "optimization_own")?,
        );
        let (preprocess, preprocess_own) = (ints(b, "preprocess")?, ints(b, "preprocess_own")?);
        for i in 0..b.num_rows() {
            let Some(f) = file[i].clone() else { continue };
            info.insert(
                f,
                Info {
                    name: name[i].clone().unwrap_or_default(),
                    spelled: spelled[i].clone(),
                    source: source[i],
                    value: value[i],
                    own: own[i],
                    optimization: optimization[i],
                    optimization_own: optimization_own[i],
                    preprocess: preprocess[i],
                    preprocess_own: preprocess_own[i],
                },
            );
        }
    }

    let mut nodes: Vec<Node> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut node = |file: &str, project: bool| -> usize {
        if let Some(&n) = index.get(file) {
            return n;
        }
        let f = info.get(file);
        let kind = match f {
            Some(f) if f.source => Kind::Source,
            _ if project => Kind::Project,
            _ => Kind::External,
        };
        nodes.push(Node {
            file: file.to_owned(),
            name: f.map_or_else(|| file.to_owned(), |f| f.name.clone()),
            spelled: f.and_then(|f| f.spelled.clone()),
            kind,
            column: 0,
            value: f.map_or(0, |f| f.value),
            own: f.map_or(0, |f| f.own),
            optimization: f.map_or(0, |f| f.optimization),
            optimization_own: f.map_or(0, |f| f.optimization_own),
            preprocess: f.map_or(0, |f| f.preprocess),
            preprocess_own: f.map_or(0, |f| f.preprocess_own),
        });
        index.insert(file.to_owned(), nodes.len() - 1);
        nodes.len() - 1
    };
    let mut edges = Vec::new();
    for b in &edge_rows.batches {
        let (id, from, to, to_project) = (
            ints(b, "edge")?,
            texts(b, "from_file")?,
            texts(b, "to_file")?,
            flags(b, "to_project")?,
        );
        for i in 0..b.num_rows() {
            let (Some(from), Some(to)) = (&from[i], &to[i]) else {
                continue;
            };
            let from = node(from, true);
            let to = node(to, to_project[i]);
            edges.push(Edge {
                id: id[i],
                from,
                to,
                units: Vec::new(),
                read: Vec::new(),
            });
        }
    }
    let mut in_units = Vec::new();
    for b in &unit_rows.batches {
        let (r, edge, read) = (ints(b, "unit")?, ints(b, "edge")?, flags(b, "read")?);
        in_units.extend((0..b.num_rows()).map(|i| (r[i], edge[i], read[i])));
    }
    let units = in_units.iter().map(|r| r.0 + 1).max().unwrap_or(0).max(0) as usize;
    let words = units.div_ceil(32);
    let by_id: HashMap<i64, usize> = edges.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    for e in &mut edges {
        e.units = vec![0; words];
        e.read = vec![0; words];
    }
    for (r, edge, read) in in_units {
        let Some(&e) = by_id.get(&edge) else { continue };
        let (w, bit) = ((r / 32) as usize, 1u32 << (r % 32));
        edges[e].units[w] |= bit;
        if read {
            edges[e].read[w] |= bit;
        }
    }
    let deepest = lay_columns(&mut nodes, &edges);
    Ok(Map {
        nodes,
        edges,
        columns: deepest + 2,
        words,
    })
}

/// Puts files in columns by their includes: sources first, then the
/// project's headers by the longest way from a source (without going around
/// a circle), so that every include goes to the right, and headers from
/// outside last. Returns the deepest column of the project's.
fn lay_columns(nodes: &mut [Node], edges: &[Edge]) -> usize {
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    for e in edges {
        if nodes[e.to].kind == Kind::Project {
            next.entry(e.from).or_default().push(e.to);
        }
    }
    let mut order = Vec::new();
    let mut state = vec![0u8; nodes.len()];
    let mut back: HashSet<(usize, usize)> = HashSet::new();
    // Depth first, without recursion: each node with the next of its own to see.
    let mut visit = |start: usize, state: &mut Vec<u8>, order: &mut Vec<usize>| {
        let mut stack = vec![(start, 0usize)];
        state[start] = 1;
        while let Some(&mut (n, ref mut k)) = stack.last_mut() {
            let to = next.get(&n).map_or(&[][..], Vec::as_slice);
            if let Some(&t) = to.get(*k) {
                *k += 1;
                match state[t] {
                    1 => {
                        back.insert((n, t));
                    }
                    0 => {
                        state[t] = 1;
                        stack.push((t, 0));
                    }
                    _ => {}
                }
            } else {
                state[n] = 2;
                order.push(n);
                stack.pop();
            }
        }
    };
    for n in 0..nodes.len() {
        if nodes[n].kind == Kind::Source && state[n] == 0 {
            visit(n, &mut state, &mut order);
        }
    }
    for n in 0..nodes.len() {
        if nodes[n].kind != Kind::External && state[n] == 0 {
            visit(n, &mut state, &mut order);
        }
    }
    order.reverse();
    for n in nodes.iter_mut() {
        n.column = 0;
    }
    for &n in &order {
        if nodes[n].kind == Kind::Project {
            nodes[n].column = 1;
        }
    }
    for &n in &order {
        for &t in next.get(&n).map_or(&[][..], Vec::as_slice) {
            if !back.contains(&(n, t)) {
                nodes[t].column = nodes[t].column.max(nodes[n].column + 1);
            }
        }
    }
    let deepest = order.iter().map(|&n| nodes[n].column).max().unwrap_or(0);
    for n in nodes.iter_mut() {
        match n.kind {
            Kind::External => n.column = deepest + 1,
            Kind::Source => n.column = 0,
            Kind::Project => {}
        }
    }
    deepest
}

/// The files of each column, from top to bottom: heaviest first, then moved
/// towards what they are connected to (each to the mean place of the files
/// at the other ends of its includes, weighed by the units that have them),
/// to cross fewer lines: column by column from the left with what is to the
/// left of each, then from the right, again and again, keeping the order
/// that crosses least.
fn arrange(map: &Map, rounds: usize) -> Vec<Vec<usize>> {
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); map.columns];
    for (i, n) in map.nodes.iter().enumerate() {
        columns[n.column].push(i);
    }
    for list in &mut columns {
        list.sort_by_key(|&n| std::cmp::Reverse(map.nodes[n].value));
    }
    let rows = columns.iter().map(Vec::len).max().unwrap_or(0) as f64;
    let mut y = vec![0f64; map.nodes.len()];
    let put = |list: &[usize], y: &mut [f64]| {
        for (i, &n) in list.iter().enumerate() {
            y[n] = (rows - list.len() as f64) / 2.0 + i as f64;
        }
    };
    for list in &columns {
        put(list, &mut y);
    }
    let mut near: Vec<Vec<(usize, f64)>> = vec![Vec::new(); map.nodes.len()];
    for e in &map.edges {
        let units = count(&e.units) as f64;
        near[e.from].push((e.to, units));
        near[e.to].push((e.from, units));
    }
    let sweep = |c: usize, left: bool, columns: &mut [Vec<usize>], y: &mut [f64]| {
        let mut place = HashMap::new();
        for &n in &columns[c] {
            let (mut sum, mut weight) = (0.0, 0.0);
            for &(o, units) in &near[n] {
                let col = map.nodes[o].column;
                if (left && col < c) || (!left && col > c) {
                    sum += y[o] * units;
                    weight += units;
                }
            }
            place.insert(n, if weight > 0.0 { sum / weight } else { y[n] });
        }
        // Stable: those at the same place keep their order.
        columns[c].sort_by(|a, b| place[a].total_cmp(&place[b]));
        put(&columns[c], y);
    };
    let mut best = columns.clone();
    let mut least = crossings(map, &y);
    for _ in 0..rounds {
        for c in 1..columns.len() {
            sweep(c, true, &mut columns, &mut y);
        }
        for c in (0..columns.len().saturating_sub(1)).rev() {
            sweep(c, false, &mut columns, &mut y);
        }
        let now = crossings(map, &y);
        if now < least {
            least = now;
            best = columns.clone();
        }
    }
    best
}

/// About how many pairs of includes cross, their lines taken as straight:
/// of two that span the same columns, those whose ends are in the other
/// order.
fn crossings(map: &Map, y: &[f64]) -> usize {
    let mut spans: HashMap<(usize, usize), Vec<(f64, f64)>> = HashMap::new();
    for e in &map.edges {
        spans
            .entry((map.nodes[e.from].column, map.nodes[e.to].column))
            .or_default()
            .push((y[e.from], y[e.to]));
    }
    let mut count = 0;
    for list in spans.values_mut() {
        list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        for i in 0..list.len() {
            for j in i + 1..list.len() {
                if list[i].0 < list[j].0 && list[i].1 > list[j].1 {
                    count += 1;
                }
            }
        }
    }
    count
}

fn count(bits: &[u32]) -> u32 {
    bits.iter().map(|w| w.count_ones()).sum()
}

fn any(bits: &[u32]) -> bool {
    bits.iter().any(|&w| w != 0)
}

fn union(bits: &[u32], of: &[u32]) -> Bits {
    bits.iter().zip(of).map(|(a, b)| a | b).collect()
}

/// The edges reached from a file in some units, along the edges each unit
/// has or against them, with the units they are reached in.
fn follow(map: &Map, start: usize, units: &[u32], backwards: bool) -> HashMap<usize, Bits> {
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, e) in map.edges.iter().enumerate() {
        next.entry(if backwards { e.to } else { e.from })
            .or_default()
            .push(i);
    }
    let mut reached: HashMap<usize, Bits> = HashMap::from([(start, units.to_vec())]);
    let mut edges: HashMap<usize, Bits> = HashMap::new();
    let mut todo = VecDeque::from([start]);
    let mut queued = HashSet::from([start]);
    while let Some(n) = todo.pop_front() {
        // It can come up again, in further units.
        queued.remove(&n);
        let here = reached[&n].clone();
        for &i in next.get(&n).map_or(&[][..], Vec::as_slice) {
            let e = &map.edges[i];
            let t = if backwards { e.from } else { e.to };
            let there = reached.entry(t).or_insert_with(|| vec![0; map.words]);
            let on = edges.entry(i).or_insert_with(|| vec![0; map.words]);
            let mut more = false;
            for w in 0..map.words {
                let bits = here[w] & e.units[w];
                on[w] |= bits;
                more |= bits & !there[w] != 0;
                there[w] |= bits;
            }
            if more && queued.insert(t) {
                todo.push_back(t);
            }
        }
    }
    edges.retain(|_, bits| any(bits));
    edges
}

/// The paths that lead to a file and those it leads to, in the units that
/// have them: a map of its own, laid out anew.
fn around_of(map: &Map, at: usize) -> Map {
    let mut units = vec![0; map.words];
    for e in &map.edges {
        if e.from == at || e.to == at {
            units = union(&units, &e.units);
        }
    }
    let mut on = follow(map, at, &units, true);
    for (e, bits) in follow(map, at, &units, false) {
        let both = match on.get(&e) {
            Some(was) => union(was, &bits),
            None => bits,
        };
        on.insert(e, both);
    }
    let mut copy: HashMap<usize, usize> = HashMap::new();
    let mut nodes = Vec::new();
    let mut take = |n: usize, nodes: &mut Vec<Node>| -> usize {
        *copy.entry(n).or_insert_with(|| {
            nodes.push(map.nodes[n].clone());
            nodes.len() - 1
        })
    };
    take(at, &mut nodes);
    let mut edges = Vec::new();
    for (i, e) in map.edges.iter().enumerate() {
        let Some(bits) = on.get(&i) else { continue };
        let (from, to) = (take(e.from, &mut nodes), take(e.to, &mut nodes));
        edges.push(Edge {
            id: e.id,
            from,
            to,
            units: bits.clone(),
            read: bits.iter().zip(&e.read).map(|(a, b)| a & b).collect(),
        });
    }
    // Columns of its own, by its includes only; without those that get empty.
    lay_columns(&mut nodes, &edges);
    let mut used: Vec<usize> = nodes
        .iter()
        .map(|n| n.column)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    used.sort_unstable();
    for n in &mut nodes {
        n.column = used.binary_search(&n.column).unwrap_or(0);
    }
    Map {
        nodes,
        edges,
        columns: used.len(),
        words: map.words,
    }
}

fn json(map: Option<&Map>) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct File<'a> {
        file: &'a str,
        name: &'a str,
        spelled: Option<&'a str>,
        kind: &'static str,
        column: usize,
        row: usize,
        value: i64,
        own: i64,
        optimization: i64,
        optimization_own: i64,
        preprocess: i64,
        preprocess_own: i64,
    }
    #[derive(Serialize)]
    struct Include {
        id: i64,
        from: usize,
        to: usize,
        units: String,
        read: String,
    }
    #[derive(Serialize)]
    struct Answer<'a> {
        columns: usize,
        files: Vec<File<'a>>,
        edges: Vec<Include>,
    }
    let Some(map) = map else {
        return Ok(serde_json::to_vec(&Answer {
            columns: 0,
            files: Vec::new(),
            edges: Vec::new(),
        })?);
    };
    let mut row = vec![0; map.nodes.len()];
    for list in arrange(map, 12) {
        for (i, n) in list.into_iter().enumerate() {
            row[n] = i;
        }
    }
    let b64 = |bits: &[u32]| {
        let bytes: Vec<u8> = bits.iter().flat_map(|w| w.to_le_bytes()).collect();
        base64::engine::general_purpose::STANDARD.encode(bytes)
    };
    Ok(serde_json::to_vec(&Answer {
        columns: map.columns,
        files: map
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| File {
                file: &n.file,
                name: &n.name,
                spelled: n.spelled.as_deref(),
                kind: match n.kind {
                    Kind::Source => "source",
                    Kind::Project => "project",
                    Kind::External => "external",
                },
                column: n.column,
                row: row[i],
                value: n.value,
                own: n.own,
                optimization: n.optimization,
                optimization_own: n.optimization_own,
                preprocess: n.preprocess,
                preprocess_own: n.preprocess_own,
            })
            .collect(),
        edges: map
            .edges
            .iter()
            .map(|e| Include {
                id: e.id,
                from: e.from,
                to: e.to,
                units: b64(&e.units),
                read: b64(&e.read),
            })
            .collect(),
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, kind: Kind) -> Node {
        Node {
            file: name.into(),
            name: name.into(),
            spelled: None,
            kind,
            column: 0,
            value: 0,
            own: 0,
            optimization: 0,
            optimization_own: 0,
            preprocess: 0,
            preprocess_own: 0,
        }
    }

    fn edge(id: i64, from: usize, to: usize, units: u32) -> Edge {
        Edge {
            id,
            from,
            to,
            units: vec![units],
            read: vec![units],
        }
    }

    #[test]
    fn columns_go_by_the_longest_way_from_a_source() {
        // a.cc -> x.h -> y.h, a.cc -> y.h, y.h -> <v>, and a circle y.h -> x.h.
        let mut nodes = vec![
            file("a.cc", Kind::Source),
            file("x.h", Kind::Project),
            file("y.h", Kind::Project),
            file("v", Kind::External),
        ];
        let edges = vec![
            edge(0, 0, 1, 1),
            edge(1, 1, 2, 1),
            edge(2, 0, 2, 1),
            edge(3, 2, 3, 1),
            edge(4, 2, 1, 1),
        ];
        assert_eq!(lay_columns(&mut nodes, &edges), 2);
        let columns: Vec<usize> = nodes.iter().map(|n| n.column).collect();
        assert_eq!(columns, [0, 1, 2, 3]);
    }

    #[test]
    fn around_a_file_are_the_paths_of_the_units_through_it() {
        // Unit 1: a.cc -> x.h -> z.h; unit 2: b.cc -> z.h, b.cc -> w.h.
        let mut nodes = vec![
            file("a.cc", Kind::Source),
            file("b.cc", Kind::Source),
            file("x.h", Kind::Project),
            file("z.h", Kind::Project),
            file("w.h", Kind::Project),
        ];
        let edges = vec![
            edge(0, 0, 2, 0b01),
            edge(1, 2, 3, 0b01),
            edge(2, 1, 3, 0b10),
            edge(3, 1, 4, 0b10),
        ];
        let deepest = lay_columns(&mut nodes, &edges);
        let map = Map {
            nodes,
            edges,
            columns: deepest + 2,
            words: 1,
        };
        let part = around_of(&map, 2);
        let mut ids: Vec<i64> = part.edges.iter().map(|e| e.id).collect();
        ids.sort();
        assert_eq!(ids, [0, 1]);
        assert_eq!(part.nodes.len(), 3);
        assert_eq!(part.columns, 3);
    }
}
