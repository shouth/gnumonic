// SPDX-License-Identifier: Apache-2.0
//
// A session's database: its records as tables (Parquet, in <session>/db),
// made the first time something asks for it and kept; queried with SQL
// (DataFusion), through views that say what the numbers of the reports are.
//
// The records stay what the session is; the database can always be made
// again from them, and is when it is of another version of gnumonic.

pub mod bake;
pub mod flame;
pub mod includes;
pub mod ingest;
pub mod key;
pub mod lists;
pub mod query;
pub mod report;
pub mod table;
pub mod tables;
pub mod tree;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "gnumonic.db/11";
const DIR: &str = "db";
const STAMP: &str = "stamp.json";
/// Held by the one process that makes the database, for the others to wait.
const LOCK: &str = "db.lock";

/// What a database was made of and by, to tell whether it is still that of
/// its session.
#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Stamp {
    schema: String,
    gnumonic: String,
    /// The record files when it was made.
    records: usize,
}

impl Stamp {
    fn now(session: &Path) -> Result<Stamp> {
        Ok(Stamp {
            schema: SCHEMA.to_owned(),
            gnumonic: env!("GNUMONIC_VERSION").to_owned(),
            records: crate::records::list(session)?.len(),
        })
    }
}

/// The directory of the session's database, made first if it is not there
/// or not of this version.
pub fn ensure(session: &Path) -> Result<PathBuf> {
    let dir = session.join(DIR);
    let stamp = Stamp::now(session)?;
    let made = |dir: &Path| {
        fs::read(dir.join(STAMP))
            .ok()
            .and_then(|data| serde_json::from_slice::<Stamp>(&data).ok())
            .is_some_and(|made| made == stamp)
    };
    if made(&dir) {
        return Ok(dir);
    }
    // One process makes it at a time (gnumonic run twice at once, as an
    // agent does): the others wait, and find it made. Released when the
    // file is closed.
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(session.join(LOCK))
        .with_context(|| format!("cannot open {}", session.join(LOCK).display()))?;
    lock.lock()
        .with_context(|| format!("cannot lock {}", session.join(LOCK).display()))?;
    if made(&dir) {
        return Ok(dir);
    }
    let info = crate::summary::load_info(session)?;
    let _shown = crate::progress::start("reading the session");
    crate::progress::stage("making its tables", stamp.records);
    // Only the holder of the lock writes here: what a process that died
    // left is made again.
    let tmp = session.join(format!("{DIR}.tmp"));
    if tmp.exists() {
        fs::remove_dir_all(&tmp)?;
    }
    let result = ingest::ingest(session, &info, &tmp).and_then(|_| {
        fs::write(tmp.join(STAMP), serde_json::to_vec_pretty(&stamp)?)?;
        if dir.exists() {
            fs::remove_dir_all(&dir)
                .with_context(|| format!("cannot replace {}", dir.display()))?;
        }
        fs::rename(&tmp, &dir).with_context(|| format!("cannot write {}", dir.display()))?;
        Ok(())
    });
    if result.is_err() {
        fs::remove_dir_all(&tmp).ok();
    }
    result.map(|()| dir)
}
