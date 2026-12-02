// SPDX-License-Identifier: Apache-2.0
//
// The HTML report's page, built from web/ by build.rs: served by `gnumonic
// serve`, which answers what it asks, or written as one file with the
// answers it asks for in it (db::bake). Answers are gzipped Arrow IPC,
// base64-encoded in a script each, decompressed with the browser's
// DecompressionStream; nothing is loaded from elsewhere.

use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result};
use base64::Engine;

const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/report.html"));
/// Where in the page what it is given goes.
const PLACEHOLDER: &str = "<!--GNUMONIC_DATA-->";

/// The page as served: it asks for what it shows.
pub fn served() -> String {
    PAGE.replacen(
        PLACEHOLDER,
        "<meta name=\"gnumonic-serve\" content=\"1\">",
        1,
    )
}

/// Writes a report of baked answers to `path`: the page, with each answer
/// (gzipped Arrow IPC) in a script of its own, by the key the page asks it
/// by. Returns its size.
pub fn write_baked(path: &Path, answers: &[(String, Vec<u8>)]) -> Result<u64> {
    let (before, after) = PAGE
        .split_once(PLACEHOLDER)
        .context("the page has no place for the data")?;
    let tmp = path.with_extension("html.tmp");
    let file =
        fs::File::create(&tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
    let mut out = BufWriter::new(file);
    out.write_all(before.as_bytes())?;
    out.write_all(b"<meta name=\"gnumonic-baked\" content=\"1\">\n")?;
    for (key, data) in answers {
        writeln!(
            out,
            "<script type=\"application/octet-stream\" data-q=\"{}\">{}</script>",
            key.replace('&', "&amp;").replace('"', "&quot;"),
            base64::engine::general_purpose::STANDARD.encode(data)
        )?;
    }
    out.write_all(after.as_bytes())?;
    let size = out.into_inner()?.metadata()?.len();
    fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_one_place_for_the_data() {
        assert_eq!(PAGE.matches(PLACEHOLDER).count(), 1);
    }
}
