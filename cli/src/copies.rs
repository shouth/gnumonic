// SPDX-License-Identifier: Apache-2.0
//
// The files as the compilers read them, kept in the session when the build
// ends, so that a report shows them with the lines its records tell of, also
// after the files change or elsewhere. All that they read are kept, those from
// outside of the project too (the system's headers, say): which a report has
// is its choice.
//
// A file is kept when it has not changed since the first compiler that read
// it started: then every compiler read it as it is. One changed later (a
// header the build itself writes again, an edit during the build) is told as
// changed and not kept.
//
// sources.json lists the files; their contents are in sources/, gzip, named
// by the digest of what is in them.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::paths::{is_pseudo_file, normalize, source_path};
use crate::records::in_parallel;

const DIR: &str = "sources";
const INDEX: &str = "sources.json";
const SCHEMA: &str = "gnumonic.sources/1";

/// What a record tells of the files its compiler read.
#[derive(Debug, Deserialize)]
pub struct Read {
    process: ReadProcess,
    unit: ReadUnit,
    time: ReadTime,
    includes: Option<ReadIncludes>,
}

#[derive(Debug, Deserialize)]
struct ReadProcess {
    cwd: String,
}

#[derive(Debug, Deserialize)]
struct ReadUnit {
    main_input: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ReadTime {
    start_ns: u64,
}

#[derive(Debug, Deserialize)]
struct ReadIncludes {
    files: Vec<ReadFile>,
}

#[derive(Debug, Deserialize)]
struct ReadFile {
    path: String,
}

impl Read {
    /// Of a record's JSON; None of what is not one.
    pub fn of(record: &[u8]) -> Option<Read> {
        serde_json::from_slice(record).ok()
    }

    fn source(&self) -> Option<PathBuf> {
        source_path(&self.process.cwd, self.unit.main_input.as_deref())
    }

    /// The files it read, absolute: its source and what it included.
    fn files(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let included = self.includes.iter().flat_map(|i| &i.files);
        included
            .filter(|f| !f.path.is_empty() && !is_pseudo_file(&f.path))
            .map(|f| normalize(&Path::new(&self.process.cwd).join(&f.path)))
            .chain(self.source())
    }
}

/// A file read, as sources.json has it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    #[serde(flatten)]
    state: State,
}

/// Whether a file is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Its contents are kept: the digest that names them.
    Copy(String),
    /// It changed after a compiler that read it started.
    Changed,
    /// It could not be read (it is no longer there, say).
    Unreadable,
}

#[derive(Serialize, Deserialize)]
struct Index {
    schema: String,
    files: Vec<Entry>,
}

/// What was kept.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub files: usize,
    pub changed: usize,
    /// Of what is kept, compressed.
    pub bytes: u64,
}

/// Keeps the files that the compilers whose records `reads` are read, in the
/// session at `session`. Of configure checks none.
pub fn keep(session: &Path, reads: &[Read]) -> Result<Kept> {
    let reads: Vec<&Read> = reads
        .iter()
        .filter(|r| !crate::checks::is_check(&r.process.cwd))
        .collect();
    // Each file, and when the first compiler that read it started.
    let mut first: BTreeMap<PathBuf, u64> = BTreeMap::new();
    for r in &reads {
        for path in r.files() {
            let start = first.entry(path).or_insert(u64::MAX);
            *start = (*start).min(r.time.start_ns);
        }
    }
    let files: Vec<(PathBuf, u64)> = first.into_iter().collect();
    let dir = session.join(DIR);
    fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    // A file's time of change, on the clock of the compilers' times.
    let offset = realtime_ns() as i128 - monotonic_ns() as i128;
    let results = in_parallel(&files, |(path, start)| {
        copy(path, &dir, |changed| changed - offset > *start as i128)
    });
    let mut kept = Kept::default();
    let mut entries = Vec::with_capacity(files.len());
    for ((path, _), result) in files.into_iter().zip(results) {
        let (entry, bytes) = result;
        match &entry {
            State::Copy(_) => kept.files += 1,
            State::Changed => kept.changed += 1,
            State::Unreadable => {}
        }
        kept.bytes += bytes;
        entries.push(Entry { path, state: entry });
    }
    let index = Index {
        schema: SCHEMA.to_owned(),
        files: entries,
    };
    let path = session.join(INDEX);
    let tmp = session.join(format!("{INDEX}.tmp"));
    fs::write(&tmp, serde_json::to_vec(&index)?)
        .and_then(|()| fs::rename(&tmp, &path))
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(kept)
}

/// Copies a file into `dir` unless `changed` says that its time of change (ns
/// since the epoch) is too late; with the size of the copy, when it is new.
fn copy(path: &Path, dir: &Path, changed: impl Fn(i128) -> bool) -> (State, u64) {
    let modified = |m: &fs::Metadata| m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128;
    let Ok(before) = fs::metadata(path) else {
        return (State::Unreadable, 0);
    };
    if changed(modified(&before)) {
        return (State::Changed, 0);
    }
    let Ok(data) = fs::read(path) else {
        return (State::Unreadable, 0);
    };
    // Written while being read.
    let after = fs::metadata(path).map(|m| (modified(&m), m.len()));
    if after.ok() != Some((modified(&before), data.len() as u64)) {
        return (State::Changed, 0);
    }
    let digest = sha2::Sha256::digest(&data);
    let name: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    let target = dir.join(format!("{name}.gz"));
    if target.exists() {
        return (State::Copy(name), 0);
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let compressed = encoder.write_all(&data).and_then(|()| encoder.finish());
    // Another thread may write the same: each to a file of its own first.
    let tmp =
        dir.join(format!("{name}.{:?}.tmp", std::thread::current().id()).replace(['(', ')'], ""));
    let written = compressed.and_then(|c| {
        let size = c.len() as u64;
        fs::write(&tmp, c)
            .and_then(|()| fs::rename(&tmp, &target))
            .map(|()| size)
    });
    match written {
        Ok(size) => (State::Copy(name), size),
        Err(_) => {
            fs::remove_file(&tmp).ok();
            (State::Unreadable, 0)
        }
    }
}

fn clock_ns(clock: libc::clockid_t) -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: valid pointer to a timespec.
    unsafe { libc::clock_gettime(clock, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

fn monotonic_ns() -> u64 {
    clock_ns(libc::CLOCK_MONOTONIC)
}

fn realtime_ns() -> u64 {
    clock_ns(libc::CLOCK_REALTIME)
}

/// The files a session keeps, for a report.
#[derive(Debug, Default)]
pub struct Copies {
    dir: PathBuf,
    files: HashMap<PathBuf, State>,
}

impl Copies {
    /// Of the session at `session`; none when it keeps none.
    pub fn load(session: &Path) -> Result<Copies> {
        let path = session.join(INDEX);
        let Ok(data) = fs::read(&path) else {
            return Ok(Copies::default());
        };
        let index: Index =
            serde_json::from_slice(&data).with_context(|| format!("invalid {}", path.display()))?;
        if index.schema != SCHEMA {
            return Ok(Copies::default());
        }
        Ok(Copies {
            dir: session.join(DIR),
            files: index.files.into_iter().map(|e| (e.path, e.state)).collect(),
        })
    }

    /// Whether a file (absolute) is kept; None when it is not of the
    /// project.
    pub fn of(&self, path: &Path) -> Option<&State> {
        self.files.get(path)
    }

    /// The contents of a file (absolute) when it is kept, as text.
    pub fn text(&self, path: &Path) -> Option<String> {
        let Some(State::Copy(name)) = self.of(path) else {
            return None;
        };
        let file = fs::File::open(self.dir.join(format!("{name}.gz"))).ok()?;
        let mut data = Vec::new();
        flate2::read::GzDecoder::new(file)
            .read_to_end(&mut data)
            .ok()?;
        Some(match String::from_utf8(data) {
            Ok(text) => text,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(cwd: &str, input: &str, start_ns: u64, files: &[&str]) -> Read {
        let files: Vec<_> = files
            .iter()
            .map(|f| serde_json::json!({"path": f, "found_in": "", "system": false}))
            .collect();
        let json = serde_json::json!({
            "process": {"cwd": cwd, "pid": 1},
            "unit": {"main_input": input},
            "time": {"start_ns": start_ns, "end_ns": 0},
            "includes": {"files": files},
        });
        Read::of(&serde_json::to_vec(&json).unwrap()).unwrap()
    }

    #[test]
    fn files_are_kept_as_read() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("p");
        fs::create_dir_all(p.join("src/build")).unwrap();
        fs::write(p.join("src/a.cc"), "#include \"a.h\"\n").unwrap();
        fs::write(p.join("src/b.cc"), "#include \"a.h\"\n").unwrap();
        fs::write(p.join("src/a.h"), "int a;\n").unwrap();
        fs::write(p.join("src/gen.h"), "int g;\n").unwrap();
        fs::create_dir_all(p.join("include")).unwrap();
        fs::write(p.join("include/i.h"), "int i;\n").unwrap();
        // From outside of the project, as the system's headers are.
        let sys = tmp.path().join("usr/include");
        fs::create_dir_all(&sys).unwrap();
        fs::write(sys.join("s.h"), "int s;\n").unwrap();
        let s_h = sys.join("s.h");
        let session = tmp.path().join("s");
        fs::create_dir_all(&session).unwrap();
        let cwd = p.join("src/build");
        let cwd = cwd.to_str().unwrap();
        let now = monotonic_ns();
        let reads = [
            read(
                cwd,
                "../a.cc",
                now,
                &["../a.cc", "../a.h", s_h.to_str().unwrap(), "<built-in>"],
            ),
            read(
                cwd,
                "../b.cc",
                now,
                &["../b.cc", "../a.h", "../gone.h", "../../include/i.h"],
            ),
            // Started before gen.h was written (an hour ago, or when the
            // machine started, if that is later): it changed.
            read(
                cwd,
                "../c.cc",
                now.saturating_sub(3_600_000_000_000),
                &["../gen.h"],
            ),
        ];
        let kept = keep(&session, &reads).unwrap();
        assert_eq!((kept.files, kept.changed), (5, 1));

        let copies = Copies::load(&session).unwrap();
        assert_eq!(
            copies.text(&p.join("src/a.cc")).as_deref(),
            Some("#include \"a.h\"\n")
        );
        assert_eq!(copies.of(&p.join("src/gen.h")), Some(&State::Changed));
        assert_eq!(copies.of(&p.join("src/gone.h")), Some(&State::Unreadable));
        assert_eq!(copies.text(&s_h).as_deref(), Some("int s;\n"));
        // The same contents are kept once.
        assert_eq!(
            copies.text(&p.join("include/i.h")).as_deref(),
            Some("int i;\n")
        );
        assert_eq!(fs::read_dir(session.join(DIR)).unwrap().count(), 4);
    }
}
