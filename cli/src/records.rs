// SPDX-License-Identifier: Apache-2.0
//
// The records of a session: one file per compiler process in inv/.
//
// The plugin writes them as JSON. After the build they are compressed, each on
// its own and as it is: nothing is read into memory or put together, so that it
// takes no time to speak of after a large build. Reports read either, and only
// the beginning of the records of runs that they are not of.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::invocation::{self, Invocation, MemoryInfo, TimeInfo, UnitInfo};
use crate::paths::source_path;
use crate::pch::Pch;

const PLAIN: &str = ".json";
const COMPRESSED: &str = ".json.gz";

pub fn dir(session: &Path) -> PathBuf {
    session.join("inv")
}

/// Compress the records of a session. Returns how many there are; one that
/// cannot be compressed stays as it is, and is told with the error.
pub fn compress(session: &Path) -> Result<Compressed> {
    let files = list(session)?;
    let plain: Vec<&PathBuf> = files.iter().filter(|p| !is_compressed(p)).collect();
    let results = in_parallel(&plain, |path| compress_file(path));
    let mut compressed = Compressed {
        units: files.len(),
        ..Compressed::default()
    };
    for result in results {
        match result {
            Ok(read) => compressed.reads.extend(read),
            Err(err) => compressed.errors.push(err),
        }
    }
    Ok(compressed)
}

/// Of the records compressed: how many there are, what could not be done,
/// and what each tells of the files its compiler read.
#[derive(Debug, Default)]
pub struct Compressed {
    pub units: usize,
    pub errors: Vec<io::Error>,
    pub reads: Vec<crate::copies::Read>,
}

fn compress_file(path: &Path) -> io::Result<Option<crate::copies::Read>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let data = fs::read(path)?;
    let read = crate::copies::Read::of(&data);
    encoder.write_all(&data)?;
    let target = path.with_extension("json.gz");
    let tmp = path.with_extension("json.gz.tmp");
    let written = fs::write(&tmp, encoder.finish()?).and_then(|()| fs::rename(&tmp, &target));
    if let Err(err) = written {
        fs::remove_file(&tmp).ok();
        return Err(err);
    }
    fs::remove_file(path).map(|()| read)
}

/// What the beginning of a record tells of a compiler run.
#[derive(Debug, Clone)]
pub struct Head {
    pub cwd: String,
    /// Absolute.
    pub source: Option<PathBuf>,
    pub time: TimeInfo,
    pub peak_rss_bytes: u64,
    pub pch: Pch,
}

#[derive(Debug, Default)]
pub struct Records {
    pub read: Vec<Invocation>,
    /// Of the records that were not to be read.
    pub heads: Vec<Head>,
    /// Files that cannot be read (truncated by a crash, say).
    pub unreadable: Vec<PathBuf>,
}

/// The records of a session that `select` wants, given the heads of all.
pub fn read(session: &Path, select: impl FnOnce(&[Head]) -> Vec<bool>) -> Result<Records> {
    let mut records = Records::default();
    let mut unreadable = Vec::new();
    let mut heads = Vec::new();
    let mut readable = Vec::new();
    let files = list(session)?;
    let results = in_parallel(&files, |path| read_head(path));
    for (path, result) in files.into_iter().zip(results) {
        match result {
            Ok(head) => {
                heads.push(head);
                readable.push(path);
            }
            Err(_) => unreadable.push(path),
        }
    }

    let wanted = select(&heads);
    let mut files = Vec::new();
    for ((head, path), wanted) in heads.into_iter().zip(readable).zip(wanted) {
        match wanted {
            true => files.push(path),
            false => records.heads.push(head),
        }
    }
    let results = in_parallel(&files, |path| read_file(path));
    for (path, result) in files.into_iter().zip(results) {
        match result {
            Ok(record) => records.read.push(record),
            Err(_) => unreadable.push(path),
        }
    }
    unreadable.sort();
    records.unreadable = unreadable;
    Ok(records)
}

pub fn read_file(path: &Path) -> Result<Invocation> {
    let mut data = Vec::new();
    open(path)?
        .read_to_end(&mut data)
        .with_context(|| format!("cannot read {}", path.display()))?;
    Invocation::from_slice(&data).with_context(|| format!("invalid record {}", path.display()))
}

pub fn read_head(path: &Path) -> Result<Head> {
    let mut head = None;
    let reader = BufReader::with_capacity(16 << 10, open(path)?);
    // Not being at the end of the record then is an error.
    let end = serde_json::Deserializer::from_reader(reader).deserialize_map(HeadOf(&mut head));
    head.ok_or_else(|| match end {
        Ok(()) => anyhow!("not a gnumonic record"),
        Err(err) => err.into(),
    })
    .and_then(|(schema, head)| match schema == invocation::SCHEMA {
        true => Ok(head),
        false => bail!("unsupported schema {schema:?}"),
    })
    .with_context(|| format!("invalid record {}", path.display()))
}

fn open(path: &Path) -> Result<Box<dyn Read>> {
    let file = fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    Ok(match is_compressed(path) {
        true => Box::new(flate2::read::GzDecoder::new(file)),
        false => Box::new(file),
    })
}

/// Reads a record until it has what a head needs, which the plugin writes at
/// first: the schema and the head.
struct HeadOf<'a>(&'a mut Option<(String, Head)>);

impl<'de> Visitor<'de> for HeadOf<'_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a record")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        #[derive(Deserialize)]
        struct Process {
            cwd: String,
            argv: Vec<String>,
        }
        let mut schema: Option<String> = None;
        let mut process: Option<Process> = None;
        let mut unit: Option<UnitInfo> = None;
        let mut time: Option<TimeInfo> = None;
        let mut memory: Option<MemoryInfo> = None;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "schema" => schema = Some(map.next_value()?),
                "process" => process = Some(map.next_value()?),
                "unit" => unit = Some(map.next_value()?),
                "time" => time = Some(map.next_value()?),
                "memory" => memory = Some(map.next_value()?),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            (schema, process, unit, time, memory) = match (schema, process, unit, time, memory) {
                (Some(schema), Some(process), Some(unit), Some(time), Some(memory)) => {
                    let head = Head {
                        source: source_path(&process.cwd, unit.main_input.as_deref()),
                        pch: Pch::new(&process.cwd, &process.argv),
                        cwd: process.cwd,
                        time,
                        peak_rss_bytes: memory.peak_rss_bytes,
                    };
                    *self.0 = Some((schema, head));
                    return Ok(());
                }
                parts => parts,
            };
        }
        Ok(())
    }
}

fn is_compressed(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "gz")
}

/// The files of the records, in the order of their names. One that was being
/// compressed when that was interrupted can be there in both forms.
pub fn list(session: &Path) -> Result<Vec<PathBuf>> {
    let inv = dir(session);
    let mut files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for entry in fs::read_dir(&inv).with_context(|| format!("cannot read {}", inv.display()))? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let stem = [COMPRESSED, PLAIN]
            .iter()
            .find_map(|e| name.strip_suffix(e));
        if let Some(stem) = stem.map(str::to_owned) {
            let file = files.entry(stem).or_insert_with(|| path.clone());
            if is_compressed(file) {
                *file = path;
            }
        }
    }
    Ok(files.into_values().collect())
}

/// `f` of each item, in their order.
pub fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, NonZero::get);
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else {
                return done;
            };
            done.push((i, f(item)));
        }
    };
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        let others: Vec<_> = (1..threads.min(items.len()))
            .map(|_| scope.spawn(work))
            .collect();
        let mut results = work();
        for other in others {
            match other.join() {
                Ok(done) => results.extend(done),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        results
    });
    results.sort_unstable_by_key(|&(i, _)| i);
    results.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(pid: u32) -> String {
        crate::invocation::test_value(serde_json::json!({
            "process": {"pid": pid, "ppid": 0, "cwd": "/p", "argv": []},
        }))
        .to_string()
    }

    fn all(heads: &[Head]) -> Vec<bool> {
        vec![true; heads.len()]
    }

    fn names(session: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir(session))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn compressed_records_are_read_like_plain_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let session = tmp.path();
        fs::create_dir(dir(session)).unwrap();
        for pid in [1, 2, 3] {
            fs::write(dir(session).join(format!("{pid}-9.json")), record(pid)).unwrap();
        }
        fs::write(dir(session).join("2-10.json"), "{\"schema\":").unwrap();
        fs::write(dir(session).join("4-9.json.tmp"), "").unwrap();
        let pids = || -> (Vec<i64>, usize) {
            let records = read(session, all).unwrap();
            let pids = records.read.iter().map(|r| r.process.pid).collect();
            (pids, records.unreadable.len())
        };
        assert_eq!(pids(), (vec![1, 2, 3], 1));

        let c = compress(session).unwrap();
        assert_eq!((c.units, c.errors.len()), (4, 0));
        let compressed = ["1-9.json.gz", "2-10.json.gz", "2-9.json.gz", "3-9.json.gz"];
        assert_eq!(names(session)[..4], compressed);
        assert_eq!(pids(), (vec![1, 2, 3], 1));

        // One came later, and compressing another was interrupted.
        fs::write(dir(session).join("5-9.json"), record(5)).unwrap();
        fs::write(dir(session).join("3-9.json"), record(3)).unwrap();
        assert_eq!(pids(), (vec![1, 2, 3, 5], 1));
        assert_eq!(compress(session).unwrap().units, 5);
        assert_eq!(pids(), (vec![1, 2, 3, 5], 1));
    }

    #[test]
    fn only_the_beginning_is_read_of_records_that_are_not_wanted() {
        let tmp = tempfile::tempdir().unwrap();
        let session = tmp.path();
        fs::create_dir(dir(session)).unwrap();
        // As the plugin orders it, and cut off.
        let beginning = format!(
            r#"{{"schema":"{}","gcc":{{}},"process":{{"pid":1,"ppid":0,"cwd":"/p/b","argv":["x"]}},
            "unit":{{"main_input":"../a.cc"}},
            "time":{{"start_ns":3,"end_ns":5,"user_ns":0,"sys_ns":0}},
            "memory":{{"peak_rss_bytes":7}},"functions":[[1,"#,
            invocation::SCHEMA
        );
        fs::write(dir(session).join("1-1.json"), beginning).unwrap();
        fs::write(dir(session).join("2-1.json"), record(2)).unwrap();
        compress(session).unwrap();
        let other = record(3).replace("gnumonic.invocation/", "gnumonic.invocation/x");
        fs::write(dir(session).join("3-1.json"), other).unwrap();
        fs::write(dir(session).join("4-1.json"), r#"{"schema": "x"}"#).unwrap();

        let records = read(session, |heads| {
            heads.iter().map(|h| h.cwd == "/p").collect()
        })
        .unwrap();
        assert_eq!((records.read.len(), records.heads.len()), (1, 1));
        assert_eq!(records.unreadable.len(), 2);
        let head = &records.heads[0];
        assert_eq!(head.source.as_deref(), Some(Path::new("/p/a.cc")));
        assert_eq!((head.time.wall_ns(), head.peak_rss_bytes), (2, 7));
        // Wanted, it is not there as a whole.
        assert_eq!(read(session, all).unwrap().unreadable.len(), 3);
    }

    #[test]
    fn results_are_in_order() {
        let items: Vec<usize> = (0..1000).collect();
        assert_eq!(
            in_parallel(&items, |i| i * 2),
            items.iter().map(|i| i * 2).collect::<Vec<_>>()
        );
        assert!(in_parallel(&[], |i: &usize| *i).is_empty());
    }
}
