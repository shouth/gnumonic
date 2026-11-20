// SPDX-License-Identifier: Apache-2.0
//
// The per-compiler-process record written by the gnumonic plugin
// (schema "gnumonic.invocation/1"), and normalization of GCC's timevar report.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

pub const SCHEMA: &str = "gnumonic.invocation/1";

#[derive(Debug, Clone, Deserialize)]
pub struct Invocation {
    pub schema: String,
    pub gcc: GccInfo,
    pub process: ProcessInfo,
    pub unit: UnitInfo,
    pub time: TimeInfo,
    pub memory: MemoryInfo,
    pub timevars: Option<RawTimevars>,
    pub passes: Vec<PassStat>,
    pub functions_topk: Vec<FunctionStat>,
    pub functions_total: u64,
    pub status: Status,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GccInfo {
    pub version: String,
    pub datestamp: Option<String>,
    pub devphase: Option<String>,
    pub revision: Option<String>,
    /// Compiler proper, e.g. "cc1plus".
    pub frontend: Option<String>,
    /// Language hook name, e.g. "GNU C++17".
    pub language: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProcessInfo {
    pub pid: i64,
    pub ppid: i64,
    pub cwd: String,
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UnitInfo {
    pub main_input: Option<String>,
    pub dump_base: Option<String>,
    pub dump_dir: Option<String>,
    pub asm_output: Option<String>,
}

/// Times from CLOCK_MONOTONIC, comparable across processes on one machine.
#[derive(Debug, Clone, Deserialize)]
pub struct TimeInfo {
    /// When the plugin was initialised (shortly after the process started).
    pub start_ns: u64,
    /// When GCC finished (PLUGIN_FINISH).
    pub end_ns: u64,
    pub user_ns: u64,
    pub sys_ns: u64,
}

impl TimeInfo {
    pub fn wall_ns(&self) -> u64 {
        self.end_ns.saturating_sub(self.start_ns)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct MemoryInfo {
    /// Peak resident set size of the compiler process (getrusage ru_maxrss).
    pub peak_rss_bytes: u64,
}

/// GCC's timevar report as emitted by the plugin: GCC's own JSON (GCC 14+) or
/// the text of -ftime-report (earlier versions).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "format", content = "data")]
pub enum RawTimevars {
    #[serde(rename = "gcc-json")]
    Json(serde_json::Value),
    #[serde(rename = "gcc-text")]
    Text(String),
}

#[derive(Debug, Clone, Deserialize)]
pub struct PassStat {
    pub name: String,
    /// "gimple", "rtl", "simple_ipa" or "ipa".
    #[serde(rename = "type")]
    pub kind: String,
    /// Top-level pass list: "lowering", "small_ipa", "regular_ipa",
    /// "late_ipa", "rest" or "other".
    pub list: String,
    pub count: u64,
    pub inclusive_ns: u64,
    pub self_ns: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FunctionStat {
    pub name: String,
    pub location: String,
    pub passes_ns: u64,
    pub parse_ns: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Status {
    pub errors: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Diagnostics {
    pub markers_without_pass: u64,
    pub stale_pass_frames: u64,
    pub timer_owned: bool,
    pub finish_ns: u64,
}

/// One timevar, normalized across GCC versions. Values below GCC's reporting
/// threshold (about 5 ms) are omitted by GCC itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Timevar {
    pub name: String,
    pub wall_ns: u64,
    /// Bytes allocated in the GC heap while this timevar was active (not live
    /// memory: freed allocations are included).
    pub ggc_bytes: u64,
    pub children: Vec<Timevar>,
}

impl Invocation {
    pub fn from_slice(data: &[u8]) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_slice(data)?;
        match value.get("schema").and_then(|s| s.as_str()) {
            Some(SCHEMA) => {}
            Some(other) => bail!("unsupported schema {other:?} (expected {SCHEMA:?})"),
            None => bail!("not a gnumonic invocation record"),
        }
        Ok(serde_json::from_value(value)?)
    }

    pub fn read(path: &Path) -> Result<Self> {
        let data =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::from_slice(&data).with_context(|| format!("invalid record {}", path.display()))
    }

    /// The timevar report, normalized. Empty when timevars were disabled.
    /// The "TOTAL" pseudo-timevar is included as reported by GCC.
    pub fn timevars(&self) -> Result<Vec<Timevar>> {
        match &self.timevars {
            None => Ok(Vec::new()),
            Some(RawTimevars::Json(value)) => parse_json_timevars(value),
            Some(RawTimevars::Text(text)) => Ok(parse_text_timevars(text)),
        }
    }
}

fn parse_json_timevars(value: &serde_json::Value) -> Result<Vec<Timevar>> {
    #[derive(Deserialize)]
    struct Report {
        timevars: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        name: String,
        elapsed: Elapsed,
        #[serde(default)]
        children: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Elapsed {
        /// Seconds.
        wall: f64,
        ggc_mem: u64,
    }
    fn convert(entry: Entry) -> Timevar {
        Timevar {
            name: entry.name,
            wall_ns: (entry.elapsed.wall * 1e9).round() as u64,
            ggc_bytes: entry.elapsed.ggc_mem,
            children: entry.children.into_iter().map(convert).collect(),
        }
    }
    let report = Report::deserialize(value).context("unexpected GCC timevar JSON")?;
    Ok(report.timevars.into_iter().map(convert).collect())
}

/// Parse the -ftime-report table printed by GCC 13 and earlier:
///
/// ```text
///  phase parsing                      :   0.22 ( 42%)   0.40 ( 68%)   0.61 ( 55%)    41M ( 60%)
///  `- template instantiation          :   0.05 (  9%)   0.02 (  3%)   0.07 (  6%)  8168k ( 12%)
///  TOTAL                              :   0.53          0.59          1.10           69M
/// ```
///
/// The columns present depend on the host, but wall time is always the one
/// before the final GGC column. Precision is 10 ms.
fn parse_text_timevars(text: &str) -> Vec<Timevar> {
    let mut result: Vec<Timevar> = Vec::new();
    for line in text.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if !line.starts_with(' ') {
            continue;
        }
        let values: Vec<&str> = rest
            .split_whitespace()
            .filter(|t| *t != "(" && !t.contains('%'))
            .collect();
        let [.., wall, ggc] = values.as_slice() else {
            continue;
        };
        let (Ok(wall), Some(ggc)) = (wall.parse::<f64>(), parse_size_amount(ggc)) else {
            continue;
        };
        let name = name.trim();
        let (is_child, name) = match name.strip_prefix("`- ") {
            Some(child) => (true, child),
            None => (false, name),
        };
        let timevar = Timevar {
            name: name.to_owned(),
            wall_ns: (wall * 1e9).round() as u64,
            ggc_bytes: ggc,
            children: Vec::new(),
        };
        match result.last_mut() {
            Some(parent) if is_child => parent.children.push(timevar),
            _ => result.push(timevar),
        }
    }
    result
}

/// GCC's SIZE_AMOUNT: a number with an optional k/M/G suffix (powers of 1024).
fn parse_size_amount(token: &str) -> Option<u64> {
    let (digits, scale) = match token.as_bytes().last()? {
        b'k' => (&token[..token.len() - 1], 1u64 << 10),
        b'M' => (&token[..token.len() - 1], 1 << 20),
        b'G' => (&token[..token.len() - 1], 1 << 30),
        _ => (token, 1),
    };
    digits.parse::<u64>().ok().map(|n| n * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT_REPORT: &str = "
Time variable                                   usr           sys          wall           GGC
 phase setup                        :   0.00 (  0%)   0.00 (  0%)   0.01 (  1%)  1882k (  3%)
 phase parsing                      :   0.22 ( 42%)   0.40 ( 68%)   0.61 ( 55%)    41M ( 60%)
 |name lookup                       :   0.09 ( 17%)   0.09 ( 15%)   0.14 ( 13%)  2321k (  3%)
 `- template instantiation          :   0.02 (  4%)   0.01 (  2%)   0.03 (  3%)   512k (  1%)
 phase finalize                     :   0.00 (  0%)   0.01 (  2%)   0.00 (  0%)     0  (  0%)
 TOTAL                              :   0.53          0.59          1.10           69M
";

    #[test]
    fn text_timevars() {
        let tv = parse_text_timevars(TEXT_REPORT);
        let names: Vec<_> = tv.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "phase setup",
                "phase parsing",
                "|name lookup",
                "phase finalize",
                "TOTAL"
            ]
        );
        assert_eq!(tv[1].wall_ns, 610_000_000);
        assert_eq!(tv[1].ggc_bytes, 41 << 20);
        assert_eq!(tv[2].children.len(), 1);
        assert_eq!(tv[2].children[0].name, "template instantiation");
        assert_eq!(tv[2].children[0].ggc_bytes, 512 << 10);
        assert_eq!(tv[3].ggc_bytes, 0);
        assert_eq!(tv[4].wall_ns, 1_100_000_000);
    }

    #[test]
    fn json_timevars() {
        let value = serde_json::json!({
            "timevars": [
                {"name": "phase parsing", "elapsed": {"user": 0.24, "sys": 0.42, "wall": 0.64, "ggc_mem": 41564512},
                 "children": [{"name": "template instantiation", "elapsed": {"wall": 0.05, "ggc_mem": 1024}}]},
                {"name": "TOTAL", "elapsed": {"wall": 1.2, "ggc_mem": 70000000}}
            ],
            "CHECKING_P": false
        });
        let tv = parse_json_timevars(&value).unwrap();
        assert_eq!(tv.len(), 2);
        assert_eq!(tv[0].wall_ns, 640_000_000);
        assert_eq!(tv[0].children[0].name, "template instantiation");
        assert_eq!(tv[1].name, "TOTAL");
    }

    #[test]
    fn size_amounts() {
        assert_eq!(parse_size_amount("0"), Some(0));
        assert_eq!(parse_size_amount("1882k"), Some(1882 << 10));
        assert_eq!(parse_size_amount("41M"), Some(41 << 20));
        assert_eq!(parse_size_amount("x"), None);
    }

    #[test]
    fn rejects_other_schema() {
        let err = Invocation::from_slice(br#"{"schema": "something/2"}"#).unwrap_err();
        assert!(err.to_string().contains("unsupported schema"));
    }
}
