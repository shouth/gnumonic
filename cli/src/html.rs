// SPDX-License-Identifier: Apache-2.0
//
// The HTML report: a single self-contained file. The view data (see `view`)
// is gzip-compressed and base64-encoded into the page, which decompresses it
// with the browser's DecompressionStream; nothing is loaded from elsewhere.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use base64::Engine;

use crate::include_cost::Measurement;
use crate::invocation::Invocation;
use crate::limits::Limits;
use crate::summary::{SessionInfo, Summary};
use crate::view;

const TEMPLATE: &str = include_str!("../assets/report.html");
const PLACEHOLDER: &str = "__GNUMONIC_DATA__";

pub fn render(
    session: &SessionInfo,
    records: &[Invocation],
    summary: &Summary,
    include_costs: &[Measurement],
    limits: &Limits,
) -> Result<String> {
    let view = view::build(session, records, summary, include_costs, limits);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    serde_json::to_writer(&mut encoder, &view)?;
    let compressed = encoder.finish()?;
    let data = base64::engine::general_purpose::STANDARD.encode(compressed);
    Ok(TEMPLATE.replacen(PLACEHOLDER, &data, 1))
}

pub fn write(path: &Path, html: &str) -> Result<()> {
    let tmp = path.with_extension("html.tmp");
    let mut file =
        fs::File::create(&tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
    file.write_all(html.as_bytes())?;
    fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}
