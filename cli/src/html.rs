// SPDX-License-Identifier: Apache-2.0
//
// The HTML report: a single self-contained file. The page is built from web/ by
// build.rs. The view data (see `view`) is gzip-compressed and base64-encoded
// into it, and decompressed with the browser's DecompressionStream; nothing is
// loaded from elsewhere.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use base64::Engine;

use crate::invocation::Invocation;
use crate::limits::Limits;
use crate::summary::{SessionInfo, Summary};
use crate::view;

const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/report.html"));
const PLACEHOLDER: &str = "__GNUMONIC_DATA__";

pub fn render(
    session: &SessionInfo,
    records: &[Invocation],
    summary: &Summary,
    limits: &Limits,
) -> Result<String> {
    let view = view::build(session, records, summary, limits);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    serde_json::to_writer(&mut encoder, &view)?;
    let compressed = encoder.finish()?;
    let data = base64::engine::general_purpose::STANDARD.encode(compressed);
    Ok(PAGE.replacen(PLACEHOLDER, &data, 1))
}

pub fn write(path: &Path, html: &str) -> Result<()> {
    let tmp = path.with_extension("html.tmp");
    let mut file =
        fs::File::create(&tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
    file.write_all(html.as_bytes())?;
    fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_one_place_for_the_data() {
        assert_eq!(PAGE.matches(PLACEHOLDER).count(), 1);
    }
}
