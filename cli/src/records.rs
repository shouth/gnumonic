// SPDX-License-Identifier: Apache-2.0
//
// The records of a session: one file per compiler process in inv/.
//
// The plugin writes them as JSON. After the build they are compressed, each on
// its own and as it is: nothing is read into memory or put together, so that it
// takes no time to speak of after a large build. Reports read either.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result};

use crate::invocation::Invocation;

const PLAIN: &str = ".json";
const COMPRESSED: &str = ".json.gz";

pub fn dir(session: &Path) -> PathBuf {
    session.join("inv")
}

/// Compress the records of a session. Returns how many there are; one that
/// cannot be compressed stays as it is, and is told with the error.
pub fn compress(session: &Path) -> Result<(usize, Vec<io::Error>)> {
    let files = list(session)?;
    let plain: Vec<&PathBuf> = files.iter().filter(|p| !is_compressed(p)).collect();
    let results = in_parallel(&plain, |path| compress_file(path));
    Ok((
        files.len(),
        results.into_iter().filter_map(Result::err).collect(),
    ))
}

fn compress_file(path: &Path) -> io::Result<()> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&fs::read(path)?)?;
    let target = path.with_extension("json.gz");
    let tmp = path.with_extension("json.gz.tmp");
    let written = fs::write(&tmp, encoder.finish()?).and_then(|()| fs::rename(&tmp, &target));
    if let Err(err) = written {
        fs::remove_file(&tmp).ok();
        return Err(err);
    }
    fs::remove_file(path)
}

/// The records of a session, and the files that cannot be read (truncated by a
/// crash, say).
pub fn read(session: &Path) -> Result<(Vec<Invocation>, Vec<PathBuf>)> {
    let files = list(session)?;
    let results = in_parallel(&files, |path| read_file(path));
    let mut records = Vec::with_capacity(files.len());
    let mut unreadable = Vec::new();
    for (path, result) in files.into_iter().zip(results) {
        match result {
            Ok(record) => records.push(record),
            Err(_) => unreadable.push(path),
        }
    }
    Ok((records, unreadable))
}

fn read_file(path: &Path) -> Result<Invocation> {
    if !is_compressed(path) {
        return Invocation::read(path);
    }
    let mut data = Vec::new();
    let file = fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    flate2::read::GzDecoder::new(file)
        .read_to_end(&mut data)
        .with_context(|| format!("cannot decompress {}", path.display()))?;
    Invocation::from_slice(&data).with_context(|| format!("invalid record {}", path.display()))
}

fn is_compressed(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "gz")
}

/// The files of the records, in the order of their names. One that was being
/// compressed when that was interrupted can be there in both forms.
fn list(session: &Path) -> Result<Vec<PathBuf>> {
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
            let (records, unreadable) = read(session).unwrap();
            let pids = records.iter().map(|r| r.process.pid).collect();
            (pids, unreadable.len())
        };
        assert_eq!(pids(), (vec![1, 2, 3], 1));

        let (n, errors) = compress(session).unwrap();
        assert_eq!((n, errors.len()), (4, 0));
        let compressed = ["1-9.json.gz", "2-10.json.gz", "2-9.json.gz", "3-9.json.gz"];
        assert_eq!(names(session)[..4], compressed);
        assert_eq!(pids(), (vec![1, 2, 3], 1));

        // One came later, and compressing another was interrupted.
        fs::write(dir(session).join("5-9.json"), record(5)).unwrap();
        fs::write(dir(session).join("3-9.json"), record(3)).unwrap();
        assert_eq!(pids(), (vec![1, 2, 3, 5], 1));
        assert_eq!(compress(session).unwrap().0, 5);
        assert_eq!(pids(), (vec![1, 2, 3, 5], 1));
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
