// SPDX-License-Identifier: Apache-2.0
//
// The HTML report: a single self-contained file. The page is built from web/
// (npm run build) and embedded by build.rs if it is there. The view data (see
// `view`) is gzip-compressed and base64-encoded into it, and decompressed with
// the browser's DecompressionStream; nothing is loaded from elsewhere.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use base64::Engine;

use crate::include_cost::Measurement;
use crate::invocation::Invocation;
use crate::limits::Limits;
use crate::summary::{SessionInfo, Summary};
use crate::view;

const PAGE: Option<&str> = include!(concat!(env!("OUT_DIR"), "/page.rs"));
const PLACEHOLDER: &str = "__GNUMONIC_DATA__";

/// Whether this build has the report's page.
pub fn has_page() -> bool {
    PAGE.is_some()
}

pub fn render(
    session: &SessionInfo,
    records: &[Invocation],
    summary: &Summary,
    include_costs: &[Measurement],
    limits: &Limits,
) -> Result<String> {
    let Some(page) = PAGE else {
        bail!(
            "this gnumonic was built without the HTML report's page; build the page \
             (npm ci && npm run build in web/) and then gnumonic again"
        );
    };
    let view = view::build(session, records, summary, include_costs, limits);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    serde_json::to_writer(&mut encoder, &view)?;
    let compressed = encoder.finish()?;
    let data = base64::engine::general_purpose::STANDARD.encode(compressed);
    Ok(page.replacen(PLACEHOLDER, &data, 1))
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
        if let Some(page) = PAGE {
            assert_eq!(page.matches(PLACEHOLDER).count(), 1);
        }
    }
}
