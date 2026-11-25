// SPDX-License-Identifier: Apache-2.0
//
// The HTML report: a single self-contained file. The page is built from web/ by
// build.rs. The parts of the view data (see `view`) are gzip-compressed and
// base64-encoded into it, and decompressed with the browser's
// DecompressionStream; nothing is loaded from elsewhere.

use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result};
use base64::Engine;

use crate::invocation::Invocation;
use crate::limits::Limits;
use crate::records::in_parallel;
use crate::summary::{SessionInfo, Summary};
use crate::view::{self, Part};

const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/report.html"));
const PLACEHOLDER: &str = "<!--GNUMONIC_DATA-->";

/// Writes the report, and returns its size.
pub fn write(
    path: &Path,
    session: &SessionInfo,
    records: &[Invocation],
    summary: &Summary,
    limits: &Limits,
) -> Result<u64> {
    let view = view::build(session, records, summary, limits);
    let parts = in_parallel(&view.parts(), compress);
    let (before, after) = PAGE
        .split_once(PLACEHOLDER)
        .context("the page has no place for the data")?;

    let tmp = path.with_extension("html.tmp");
    let file =
        fs::File::create(&tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
    let mut out = BufWriter::new(file);
    out.write_all(before.as_bytes())?;
    for part in parts {
        let (name, data) = part?;
        let data = base64::engine::general_purpose::STANDARD.encode(data);
        writeln!(
            out,
            "<script id=\"gnumonic-{name}\" type=\"application/octet-stream\">{data}</script>"
        )?;
    }
    out.write_all(after.as_bytes())?;
    let size = out.into_inner()?.metadata()?.len();
    fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(size)
}

fn compress((name, part): &Part) -> Result<(String, Vec<u8>)> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    part.write(&mut encoder)?;
    Ok((name.clone(), encoder.finish()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_one_place_for_the_data() {
        assert_eq!(PAGE.matches(PLACEHOLDER).count(), 1);
    }
}
