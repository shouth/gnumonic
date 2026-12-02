// SPDX-License-Identifier: Apache-2.0
//
// The HTML report. The page is built from web/ by build.rs. The parts of the
// view data (see `view`) are gzip-compressed and base64-encoded, and
// decompressed with the browser's DecompressionStream; nothing is loaded from
// elsewhere.
//
// A report is a directory: the page, and each part in a script of its own
// under data/, which the page loads when it needs the part (a script loads
// from file:// where fetch does not). A large report opens as fast as a small
// one: only what is shown is read. A standalone report is one file with the
// parts in it, to send or keep as one.

use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine;

use crate::limits::Limits;
use crate::records::in_parallel;
use crate::summary::{Session, Summary};
use crate::view::{self, Part};

const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/report.html"));
pub const PLACEHOLDER: &str = "<!--GNUMONIC_DATA-->";
/// What tells a directory that a report is in it, which can be replaced.
const MARK: &str = "<meta name=\"gnumonic-data\"";
/// The page of a report directory, and where its parts are.
pub const INDEX: &str = "index.html";
const DATA: &str = "data";

/// The page, with the placeholder for its data.
pub fn page() -> &'static str {
    PAGE
}

/// How a report is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// A directory with the page and the parts in files of their own.
    Directory,
    /// One file with the parts in it.
    Standalone,
}

/// Writes the report to `path` (a directory or a file, by `form`); returns
/// its size and the file to open.
/// `with_sources`: whether it has what is in the files of the project.
pub fn write(
    path: &Path,
    form: Form,
    session: &Session,
    summary: &Summary,
    limits: &Limits,
    sources: view::SourceFiles,
) -> Result<(u64, PathBuf)> {
    let view = view::build(session, summary, limits, sources);
    // Those put as they were made, and the rest.
    let made = view.made.finish()?;
    let parts = {
        let parts = view.parts();
        crate::progress::stage("compressing", parts.len());
        in_parallel(&parts, |part| {
            let compressed = compress(part);
            crate::progress::tick();
            compressed
        })
    };
    let parts: Vec<Result<(String, Vec<u8>)>> =
        parts.into_iter().chain(made.into_iter().map(Ok)).collect();
    crate::progress::stage("writing", 0);
    let (before, after) = PAGE
        .split_once(PLACEHOLDER)
        .context("the page has no place for the data")?;
    match form {
        Form::Standalone => {
            let tmp = path.with_extension("html.tmp");
            let file = fs::File::create(&tmp)
                .with_context(|| format!("cannot create {}", tmp.display()))?;
            let mut out = BufWriter::new(file);
            out.write_all(before.as_bytes())?;
            for part in parts {
                let (name, data) = part?;
                writeln!(
                    out,
                    "<script id=\"gnumonic-{name}\" type=\"application/octet-stream\">{}</script>",
                    encode(&data)
                )?;
            }
            out.write_all(after.as_bytes())?;
            let size = out.into_inner()?.metadata()?.len();
            fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
            Ok((size, path.to_owned()))
        }
        Form::Directory => {
            let id = report_id();
            let name = path
                .file_name()
                .context("the report needs a directory name")?
                .to_string_lossy();
            let tmp = path.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
            if tmp.exists() {
                fs::remove_dir_all(&tmp)?;
            }
            fs::create_dir_all(tmp.join(DATA))
                .with_context(|| format!("cannot create {}", tmp.display()))?;
            let data_dir = tmp.join(DATA);
            let sizes = in_parallel(&parts, |part| -> Result<u64> {
                let (name, data) = part.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?;
                // Called by the page for each part it loads; the id tells a
                // part of another report.
                let script = format!("gnumonicPart(\"{id}\",\"{name}\",\"{}\");\n", encode(data));
                fs::write(data_dir.join(format!("{name}.js")), &script)?;
                Ok(script.len() as u64)
            });
            let mut size = 0;
            for s in sizes {
                size += s?;
            }
            let page = format!("{before}{MARK} content=\"{id}\">{after}");
            fs::write(tmp.join(INDEX), &page)?;
            size += page.len() as u64;
            replace(path, &tmp)?;
            Ok((size, path.join(INDEX)))
        }
    }
}

/// Puts the report written to `tmp` at `path`, in place of a report there.
fn replace(path: &Path, tmp: &Path) -> Result<()> {
    if path.exists() {
        let page = fs::read_to_string(path.join(INDEX)).unwrap_or_default();
        if !path.is_dir() || !page.contains(MARK) {
            fs::remove_dir_all(tmp)?;
            bail!(
                "{} is there and is not a gnumonic report; not replacing it",
                path.display()
            );
        }
        let old = tmp.with_extension("old");
        fs::rename(path, &old)?;
        fs::rename(tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
        fs::remove_dir_all(&old)?;
    } else {
        fs::rename(tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok(())
}

/// What tells this report's parts from those of another written at the same path.
fn report_id() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:x}-{:x}", now.as_nanos(), std::process::id())
}

/// Writes a report of baked answers to `path`: the page, with each answer
/// (gzipped Arrow IPC) in a script of its own, by the key the page asks it
/// by. Returns its size.
pub fn write_baked(path: &Path, answers: &[(String, Vec<u8>)]) -> Result<u64> {
    let (before, after) = PAGE
        .split_once(PLACEHOLDER)
        .context("the page has no place for the data")?;
    let tmp = path.with_extension("html.tmp");
    let file = fs::File::create(&tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
    let mut out = BufWriter::new(file);
    out.write_all(before.as_bytes())?;
    out.write_all(b"<meta name=\"gnumonic-baked\" content=\"1\">\n")?;
    for (key, data) in answers {
        writeln!(
            out,
            "<script type=\"application/octet-stream\" data-q=\"{}\">{}</script>",
            key.replace('&', "&amp;").replace('"', "&quot;"),
            encode(data)
        )?;
    }
    out.write_all(after.as_bytes())?;
    let size = out.into_inner()?.metadata()?.len();
    fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(size)
}

fn encode(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn compress((name, part): &Part) -> Result<(String, Vec<u8>)> {
    // JSON is written a few bytes at a time; the encoder is fast on large
    // pieces only.
    let mut out = BufWriter::with_capacity(
        1 << 16,
        flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default()),
    );
    part.write(&mut out)?;
    let encoder = out.into_inner().map_err(|e| e.into_error())?;
    Ok((name.clone(), encoder.finish()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_one_place_for_the_data() {
        assert_eq!(PAGE.matches(PLACEHOLDER).count(), 1);
    }

    #[test]
    fn replaces_a_report_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("gnumonic-html-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let written = |name: &str, page: &str| {
            let tmp = dir.join(name);
            fs::create_dir_all(&tmp).unwrap();
            fs::write(tmp.join(INDEX), page).unwrap();
            tmp
        };
        let report = dir.join("report");
        replace(&report, &written(".a", &format!("{MARK} content=\"a\">"))).unwrap();
        // Another report takes its place.
        replace(&report, &written(".b", &format!("{MARK} content=\"b\">"))).unwrap();
        assert!(
            fs::read_to_string(report.join(INDEX))
                .unwrap()
                .contains("\"b\"")
        );
        assert!(!dir.join(".a").exists() && !dir.join(".b").exists());
        // What is not a report stays.
        let other = dir.join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("notes.txt"), "mine").unwrap();
        assert!(replace(&other, &written(".c", &format!("{MARK} content=\"c\">"))).is_err());
        assert_eq!(fs::read_to_string(other.join("notes.txt")).unwrap(), "mine");
        assert!(!dir.join(".c").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
