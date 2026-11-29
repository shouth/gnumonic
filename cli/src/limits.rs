// SPDX-License-Identifier: Apache-2.0
//
// How much of the session the HTML report embeds. The records keep every
// measurement; a report may list fewer children under a parent (the passes of
// a function, say), the largest first. What a limit leaves out is still
// counted: its number and total time go into the report, so totals hold and
// the page can say what is missing.
//
// `--limit N` (or `all`) applies to every list; `--limit LIST=N` (or
// `LIST=all`) to one list, before the overall limit. Without either, each
// list has its own default; a report directory, which reads what a page
// shows as it is opened, keeps all instead.

use std::collections::HashMap;

use anyhow::{Result, bail};
use serde::Serialize;

/// The children of each parent a report may list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Count(usize),
    All,
}

/// A number, or null for all.
impl Serialize for Limit {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Limit::Count(n) => s.serialize_u64(*n as u64),
            Limit::All => s.serialize_none(),
        }
    }
}

/// A list a limit applies to.
pub struct List {
    /// Spelled `<parent>-<children>`.
    pub name: &'static str,
    pub what: &'static str,
    pub default: Limit,
}

pub const LISTS: &[List] = &[
    List {
        name: "unit-functions",
        what: "functions of a unit that have their passes under them",
        default: Limit::Count(200),
    },
    List {
        name: "function-passes",
        what: "passes under a function or a pass, at every level of nesting",
        default: Limit::Count(3),
    },
    List {
        name: "pass-functions",
        what: "functions under a pass",
        default: Limit::Count(10),
    },
    List {
        name: "body-functions",
        what: "functions and templates under a kind of function body, where a unit's front end is not told by files (in C)",
        default: Limit::Count(200),
    },
    List {
        name: "body-instances",
        what: "functions under a template or a name several have, by their bodies, where a unit's front end is not told by files (in C)",
        default: Limit::Count(5),
    },
    List {
        name: "templates",
        what: "templates, with what they request",
        default: Limit::Count(1000),
    },
    List {
        name: "template-instances",
        what: "instances of a template, the first level of its tree",
        default: Limit::Count(20),
    },
    List {
        name: "front-end",
        what: "files, functions, lines and instances at every level of the front end of a unit, of all units and of a header, and of what a function requests; without \"all\" none below 1% of it but the largest five of a part over 5%",
        default: Limit::Count(10),
    },
    List {
        name: "template-requests",
        what: "requests at every further level of a template's trees; without \"all\" none below 1% of its time but the largest five of a part over 5%",
        default: Limit::Count(8),
    },
];

#[derive(Debug, Clone, Default)]
pub struct Limits {
    overall: Option<Limit>,
    lists: HashMap<&'static str, Limit>,
}

impl Limits {
    /// From `--limit` values: `N`, `all`, `LIST=N` or `LIST=all`.
    pub fn parse(values: &[String]) -> Result<Self> {
        let mut limits = Limits::default();
        for value in values {
            match value.split_once('=') {
                None => limits.overall = Some(parse_limit(value)?),
                Some((name, limit)) => {
                    let Some(list) = LISTS.iter().find(|l| l.name == name) else {
                        let names: Vec<_> = LISTS.iter().map(|l| l.name).collect();
                        bail!(
                            "unknown list {name:?} in --limit (lists: {})",
                            names.join(", ")
                        );
                    };
                    limits.lists.insert(list.name, parse_limit(limit)?);
                }
            }
        }
        Ok(limits)
    }

    /// With `limit` for the lists that have none of their own when no
    /// overall one is given.
    pub fn otherwise(mut self, limit: Limit) -> Self {
        self.overall.get_or_insert(limit);
        self
    }

    /// The limit of a list: its own, else the overall one, else its default.
    pub fn get(&self, name: &str) -> Limit {
        let list = LISTS
            .iter()
            .find(|l| l.name == name)
            .expect("limits are asked for known lists only");
        self.lists
            .get(list.name)
            .or(self.overall.as_ref())
            .copied()
            .unwrap_or(list.default)
    }

    /// Every list's limit, by name.
    pub fn resolved(&self) -> Vec<(&'static str, Limit)> {
        LISTS.iter().map(|l| (l.name, self.get(l.name))).collect()
    }
}

fn parse_limit(s: &str) -> Result<Limit> {
    if s == "all" {
        return Ok(Limit::All);
    }
    match s.parse::<usize>() {
        Ok(n) if n > 0 => Ok(Limit::Count(n)),
        _ => bail!("invalid limit {s:?} (a positive number or \"all\")"),
    }
}

impl Limit {
    /// How many of `len` items to keep.
    pub fn keep(self, len: usize) -> usize {
        match self {
            Limit::Count(n) => n.min(len),
            Limit::All => len,
        }
    }
}

/// Help text for `--limit`, listing the lists and their defaults.
pub fn help() -> String {
    let mut text = String::from(
        "How many items each list of the report keeps per parent, the largest \
         first (the rest are counted together): N or \"all\" for every list, \
         LIST=N or LIST=all for one. Repeatable. A report directory keeps all \
         unless told; the defaults are those of a standalone report and of \
         the text report. Lists:",
    );
    for l in LISTS {
        let default = match l.default {
            Limit::Count(n) => n.to_string(),
            Limit::All => "all".to_owned(),
        };
        text.push_str(&format!(" {} ({}, default {default})", l.name, l.what));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(values: &[&str]) -> Result<Limits> {
        Limits::parse(&values.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn defaults_overall_and_per_list() {
        assert_eq!(parse(&[]).unwrap().get("function-passes"), Limit::Count(3));
        assert_eq!(
            parse(&["20"]).unwrap().get("function-passes"),
            Limit::Count(20)
        );
        assert_eq!(parse(&["all"]).unwrap().get("function-passes"), Limit::All);
        // What a report directory keeps: all, but where told otherwise.
        let dir = parse(&["templates=5"]).unwrap().otherwise(Limit::All);
        assert_eq!(
            (dir.get("templates"), dir.get("function-passes")),
            (Limit::Count(5), Limit::All)
        );
        assert_eq!(
            parse(&["7"])
                .unwrap()
                .otherwise(Limit::All)
                .get("templates"),
            Limit::Count(7)
        );
        // A list's own limit comes before the overall one, in any order.
        let l = parse(&["function-passes=all", "3"]).unwrap();
        assert_eq!(l.get("function-passes"), Limit::All);
    }

    #[test]
    fn rejects_unknown_lists_and_bad_values() {
        let err = parse(&["unit-things=3"]).unwrap_err().to_string();
        assert!(err.contains("function-passes"), "{err}");
        assert!(parse(&["0"]).is_err());
        assert!(parse(&["function-passes=many"]).is_err());
    }

    #[test]
    fn keeps_at_most_the_limit() {
        assert_eq!(Limit::Count(5).keep(3), 3);
        assert_eq!(Limit::Count(5).keep(60), 5);
        assert_eq!(Limit::All.keep(60), 60);
    }
}
