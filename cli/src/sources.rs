// SPDX-License-Identifier: Apache-2.0
//
// `gnumonic sources`: the directories of a build's sources, with what compiling
// them took: where it went, and what a report can be of. Reads only the
// beginning of the records, so that it is quick also after large builds.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write;
use std::path::{Components, Path, PathBuf};

use anyhow::{Result, bail};

use crate::paths::normalize;
use crate::report::{duration, percent, plural};
use crate::summary::Session;

/// Directories, and files in them, by the names in their paths.
#[derive(Default)]
struct Node {
    /// Empty for files.
    below: BTreeMap<OsString, Node>,
    units: usize,
    wall_ns: u64,
    share_ns: u64,
}

struct Unit<'a> {
    source: &'a Path,
    wall_ns: u64,
    share_ns: u64,
}

impl Node {
    fn add(&mut self, unit: &Unit, mut path: Components) {
        self.units += 1;
        self.wall_ns += unit.wall_ns;
        self.share_ns += unit.share_ns;
        if let Some(name) = path.next() {
            let below = self.below.entry(name.as_os_str().to_owned()).or_default();
            below.add(unit, path);
        }
    }

    fn is_dir(&self) -> bool {
        !self.below.is_empty()
    }

    /// The directory in it, when there is nothing else.
    fn only_dir(&self) -> Option<(&OsString, &Node)> {
        let mut below = self.below.iter();
        let only = below.next().filter(|(_, node)| node.is_dir());
        only.filter(|_| below.next().is_none())
    }
}

struct Row<'a> {
    level: usize,
    path: String,
    node: &'a Node,
}

/// Rows for what is in a node at `path`: directories, `depth` levels of them.
fn rows<'a>(node: &'a Node, path: &Path, level: usize, depth: usize, out: &mut Vec<Row<'a>>) {
    let mut found: Vec<(PathBuf, &Node)> = Vec::new();
    for (name, mut node) in node.below.iter().filter(|(_, n)| n.is_dir()) {
        let mut path = path.join(name);
        while let Some((name, below)) = node.only_dir() {
            path.push(name);
            node = below;
        }
        found.push((path, node));
    }
    for (path, node) in by_time(found) {
        out.push(Row {
            level,
            path: path.display().to_string(),
            node,
        });
        if level < depth {
            rows(node, &path, level + 1, depth, out);
        }
    }
}

fn file_rows<'a>(node: &'a Node, path: &Path, out: &mut Vec<Row<'a>>) {
    let files = node.below.iter().filter(|(_, n)| !n.is_dir());
    for (path, node) in by_time(files.map(|(name, n)| (path.join(name), n)).collect()) {
        out.push(Row {
            level: 1,
            path: path.display().to_string(),
            node,
        });
    }
}

fn by_time(mut nodes: Vec<(PathBuf, &Node)>) -> Vec<(PathBuf, &Node)> {
    nodes.sort_by_key(|(_, n)| std::cmp::Reverse(n.wall_ns));
    nodes
}

/// `session` with no records read. Paths are relative to `cwd`, also as shown.
pub fn render(session: &Session, cwd: &Path, path: Option<&Path>, depth: usize) -> Result<String> {
    let sweep = session.sweep();
    // No records: the others are first.
    let runs = session.others.iter().zip(&sweep.attributed);
    let units: Vec<Unit> = runs
        .filter_map(|(head, &share_ns)| {
            Some(Unit {
                source: head.source.as_deref()?,
                wall_ns: head.time.wall_ns(),
                share_ns,
            })
        })
        .collect();

    let mut inside = Node::default();
    let mut outside = Node::default();
    let mut base = PathBuf::new();
    let mut out = Vec::new();
    match path {
        Some(path) => {
            let given = normalize(&cwd.join(path));
            let real = cwd.join(path).canonicalize().ok();
            // Compilers may see it without symbolic links.
            for dir in std::iter::once(given).chain(real) {
                for unit in &units {
                    if let Ok(below) = unit.source.strip_prefix(&dir) {
                        inside.add(unit, below.components());
                    }
                }
                if inside.units > 0 {
                    base = dir.strip_prefix(cwd).map_or(dir.clone(), Path::to_owned);
                    break;
                }
            }
            if inside.units == 0 {
                bail!("no compiled source is in {}", path.display());
            }
            let shown = match base.as_os_str().is_empty() {
                true => Path::new("."),
                false => &base,
            };
            out.push(Row {
                level: 0,
                path: shown.display().to_string(),
                node: &inside,
            });
        }
        None => {
            for unit in &units {
                match unit.source.strip_prefix(cwd) {
                    Ok(below) => inside.add(unit, below.components()),
                    Err(_) => {
                        let below = unit.source.strip_prefix("/").unwrap_or(unit.source);
                        outside.add(unit, below.components());
                    }
                }
            }
        }
    }
    let mut dirs = Vec::new();
    rows(&inside, &base, 1, depth, &mut dirs);
    rows(&outside, Path::new("/"), 1, depth, &mut dirs);
    out.extend(sorted_tops(dirs));
    file_rows(&inside, &base, &mut out);

    let mut text = String::new();
    let wall_ns = session.wall_ns();
    let total: u64 = session.others.iter().map(|h| h.time.wall_ns()).sum();
    let n = session.others.len();
    let _ = writeln!(
        text,
        "{n} compiler run{}, {} in total; the build took {}\n",
        plural(n),
        duration(total),
        duration(wall_ns)
    );
    table(&mut text, &out, wall_ns);
    let unknown = n - units.len();
    if unknown > 0 {
        let _ = writeln!(text, "\nWithout a source: {unknown} run{}", plural(unknown));
    }
    if !session.checks.is_empty() {
        let n = session.checks.len();
        let checks: u64 = session.checks.iter().map(|h| h.time.wall_ns()).sum();
        let _ = writeln!(
            text,
            "\nConfigure checks: {n} run{}, {} (not included)",
            plural(n),
            duration(checks)
        );
    }
    if !session.unreadable.is_empty() {
        let _ = writeln!(
            text,
            "\n{} record(s) could not be read (compiler crashed or was killed?)",
            session.unreadable.len()
        );
    }
    Ok(text)
}

/// The rows of the first level by time, with those below them.
fn sorted_tops(rows: Vec<Row>) -> Vec<Row> {
    let mut tops: Vec<Vec<Row>> = Vec::new();
    for row in rows {
        match tops.last_mut() {
            Some(top) if row.level > 1 => top.push(row),
            _ => tops.push(vec![row]),
        }
    }
    tops.sort_by_key(|top| std::cmp::Reverse(top[0].node.wall_ns));
    tops.into_iter().flatten().collect()
}

fn table(out: &mut String, rows: &[Row], wall_ns: u64) {
    let first = rows.first().map_or(1, |r| r.level);
    let mut cells = vec![["".into(), "units".into(), "time".into(), "share*".into()]];
    cells.extend(rows.iter().map(|r| {
        [
            format!("{}{}", "  ".repeat(r.level - first), r.path),
            r.node.units.to_string(),
            duration(r.node.wall_ns),
            percent(r.node.share_ns, wall_ns),
        ]
    }));
    let width = |i: usize| {
        cells
            .iter()
            .map(|c| c[i].chars().count())
            .max()
            .unwrap_or(0)
    };
    let widths: [usize; 4] = std::array::from_fn(width);
    for [path, units, time, share] in &cells {
        let _ = writeln!(
            out,
            "  {path:<0$}  {units:>1$}  {time:>2$}  {share:>3$}",
            widths[0], widths[1], widths[2], widths[3]
        );
    }
    let _ = writeln!(
        out,
        "  * share of the build's wall time: each instant divided among the compilers running then"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::summary::tests::{head, session};

    fn lines(path: Option<&str>, depth: usize) -> Vec<String> {
        let mut session = session(
            &[],
            Vec::new(),
            vec![
                head("/ws/src/a/src/a1.cc", 0, 300_000_000),
                head("/ws/src/a/src/a2.cc", 300_000_000, 400_000_000),
                head("/ws/src/a/test/t.cc", 400_000_000, 450_000_000),
                head("/ws/src/b/src/b.cc", 450_000_000, 500_000_000),
                head("/ws/main.cc", 500_000_000, 501_000_000),
                head("/opt/x/y/z.cc", 501_000_000, 502_000_000),
            ],
        );
        session.info.end_ns = Some(1_000_000_000);
        let text = render(&session, Path::new("/ws"), path.map(Path::new), depth).unwrap();
        let lines = text.lines().skip(3).filter(|l| !l.contains('*'));
        lines
            .map(|l| {
                let indent = l.len() - l.trim_start().len();
                let cells: Vec<_> = l.split_whitespace().collect();
                format!("{}{}", " ".repeat(indent - 2), cells.join(" "))
            })
            .collect()
    }

    #[test]
    fn directories_by_time() {
        assert_eq!(
            lines(None, 2),
            [
                "src 4 500 ms 50.0%",
                "  src/a 3 450 ms 45.0%",
                "  src/b/src 1 50 ms 5.0%",
                "/opt/x/y 1 1 ms 0.1%",
                "main.cc 1 1 ms 0.1%",
            ]
        );
        assert_eq!(lines(None, 1).len(), 3);
        assert_eq!(lines(None, 3)[2], "    src/a/src 2 400 ms 40.0%");
    }

    #[test]
    fn below_a_path() {
        assert_eq!(
            lines(Some("src/a/src"), 2),
            [
                "src/a/src 2 400 ms 40.0%",
                "  src/a/src/a1.cc 1 300 ms 30.0%",
                "  src/a/src/a2.cc 1 100 ms 10.0%",
            ]
        );
        assert_eq!(lines(Some("/ws/src/a/test/t.cc"), 2).len(), 1);
        assert_eq!(lines(Some("."), 1)[0], ". 5 501 ms 50.1%");
        let session = session(&[], Vec::new(), vec![head("/ws/a.cc", 0, 1)]);
        assert!(render(&session, Path::new("/ws"), Some(Path::new("b")), 2).is_err());
    }
}
