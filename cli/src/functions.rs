// SPDX-License-Identifier: Apache-2.0
//
// Optimization time of functions across translation units.
//
// The same function is often compiled by many units: inline functions and
// template instances (vague linkage) are compiled by every unit that uses
// them, and the linker keeps one copy. Aggregating by function identity shows
// in how many units each was optimized and what that took, which explicit
// instantiation (`extern template`), moving definitions out of headers, or
// using a library in its compiled rather than header-only form changes.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::invocation::{BodyKind, Function, Invocation};
use crate::paths::display_path;

/// Functions grouped for reading: the instances of one template, identified
/// by its name with template arguments collapsed ("std::vector<...>::push_back"),
/// or a single non-template function. Also those that no unit optimizes.
#[derive(Debug, Clone, Serialize)]
pub struct GroupTotal {
    /// Template key, or the function's name.
    pub name: String,
    pub is_template: bool,
    pub file: String,
    /// Units with a body of it or optimizing it.
    pub units: usize,
    /// Distinct functions (template instances) that some unit optimizes.
    pub instances: usize,
    /// Optimization.
    pub passes_ns: u64,
    /// The front end's time in the bodies of its functions, in how many of
    /// them; not in a template's definition.
    pub front_end_ns: u64,
    pub bodies: usize,
    /// The part of both times in functions that several units process.
    pub in_several_ns: u64,
}

impl GroupTotal {
    pub fn time_ns(&self) -> u64 {
        self.passes_ns + self.front_end_ns
    }
}

/// The groups, by the front end's and optimization time.
pub fn analyze(records: &[Invocation], root: &Path) -> Vec<GroupTotal> {
    /// A function in the units: the same one of them, or the same body.
    struct Total {
        group: usize,
        ns: u64,
        units: HashSet<usize>,
    }
    impl Total {
        fn add(&mut self, unit: usize, ns: u64) {
            self.ns += ns;
            self.units.insert(unit);
        }
    }
    let mut groups: Vec<GroupTotal> = Vec::new();
    let mut group_units: Vec<HashSet<usize>> = Vec::new();
    // The same names and paths come up again and again.
    let mut group_of_name: HashMap<&str, usize> = HashMap::new();
    let mut group_index: HashMap<String, usize> = HashMap::new();
    let mut files: HashMap<String, u32> = HashMap::new();
    // Functions with optimization, by their identity; and bodies by name, file
    // and line, as a function that is not optimized has no linkage or mangled
    // name.
    let mut optimized: HashMap<String, Total> = HashMap::new();
    let mut places: HashMap<(&str, u32, i64), Total> = HashMap::new();
    for (unit, r) in records.iter().enumerate() {
        let mut shown: HashMap<&str, (String, u32)> = HashMap::new();
        for f in r.functions.iter() {
            let body = f.body.filter(|b| b.kind != BodyKind::Template);
            if f.passes_ns == 0 && body.is_none() {
                continue;
            }
            let file = f.file.map(|path| {
                &*shown.entry(path).or_insert_with(|| {
                    let path = display_path(&r.process.cwd, path, root);
                    let next = files.len() as u32;
                    let id = *files.entry(path.clone()).or_insert(next);
                    (path, id)
                })
            });
            let name = strip_clone_suffix(f.name);
            let group = *group_of_name.entry(name).or_insert_with(|| {
                let (key, is_template) = group_key(name);
                *group_index.entry(key.clone()).or_insert_with(|| {
                    groups.push(GroupTotal {
                        name: key,
                        is_template,
                        file: file.map_or_else(String::new, |(path, _)| path.clone()),
                        units: 0,
                        instances: 0,
                        passes_ns: 0,
                        front_end_ns: 0,
                        bodies: 0,
                        in_several_ns: 0,
                    });
                    group_units.push(HashSet::new());
                    groups.len() - 1
                })
            });
            group_units[group].insert(unit);
            let g = &mut groups[group];
            let empty = || Total {
                group,
                ns: 0,
                units: HashSet::new(),
            };
            if f.passes_ns > 0 {
                // Where it is defined, of one that is declared elsewhere first.
                if let Some((path, _)) = file.filter(|_| g.passes_ns == 0) {
                    g.file.clone_from(path);
                }
                g.passes_ns += f.passes_ns;
                let key = identity(&f, file.map(|(path, _)| path.as_str()));
                // Clones of a function (".isra", ".part", ...) add up.
                optimized
                    .entry(key)
                    .or_insert_with(empty)
                    .add(unit, f.passes_ns);
            }
            if let Some(b) = body {
                g.front_end_ns += b.self_ns;
                g.bodies += 1;
                let file = file.map_or(u32::MAX, |&(_, id)| id);
                places
                    .entry((name, file, f.line))
                    .or_insert_with(empty)
                    .add(unit, b.self_ns);
            }
        }
    }
    for t in places.values().filter(|t| t.units.len() > 1) {
        groups[t.group].in_several_ns += t.ns;
    }
    for t in optimized.values() {
        groups[t.group].instances += 1;
        if t.units.len() > 1 {
            groups[t.group].in_several_ns += t.ns;
        }
    }
    for (g, units) in groups.iter_mut().zip(&group_units) {
        g.units = units.len();
    }
    groups.sort_by(|a, b| {
        b.time_ns()
            .cmp(&a.time_ns())
            .then_with(|| a.name.cmp(&b.name))
    });
    groups
}

pub(crate) fn group_key(name: &str) -> (String, bool) {
    match template_key(name) {
        Some(key) => (key, true),
        None => (name.to_owned(), false),
    }
}

/// The same function in different units. Functions with internal linkage are
/// distinct per definition site even when their mangled names are equal.
pub(crate) fn identity(f: &Function, file: Option<&str>) -> String {
    let base = match f.asm_name {
        Some(asm) => strip_clone_suffix(asm),
        None => strip_clone_suffix(f.name),
    };
    if f.public || f.comdat {
        base.to_owned()
    } else {
        format!("{base}@{}:{}", file.unwrap_or("?"), f.line)
    }
}

/// GCC names clones "<name>.isra.0", "<name>.constprop.1", "<name>.part.0",
/// "<name>.cold". Elsewhere a '.' is of an ellipsis or a number.
pub(crate) fn strip_clone_suffix(name: &str) -> &str {
    let word = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    let mut name = name;
    while let Some((base, suffix)) = name.rsplit_once('.') {
        if !word(suffix) || base.is_empty() || base.ends_with('.') {
            break;
        }
        name = base;
    }
    name
}

/// Collapse template argument lists: "std::vector<Item<0> >::_M_realloc_insert"
/// becomes "std::vector<...>::_M_realloc_insert". None for names without
/// template arguments. The '<' of operator<, operator<<, operator<= and
/// operator<=> is not an argument list.
pub fn template_key(name: &str) -> Option<String> {
    let mut key = String::with_capacity(name.len());
    let mut depth = 0usize;
    let mut templated = false;
    let chars: Vec<char> = name.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '<' && depth == 0 && key.ends_with("operator") {
            while i < chars.len() && matches!(chars[i], '<' | '=' | '>') {
                key.push(chars[i]);
                i += 1;
            }
            continue;
        }
        match c {
            '<' => {
                if depth == 0 {
                    key.push_str("<...>");
                    templated = true;
                }
                depth += 1;
            }
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => key.push(c),
            _ => {}
        }
        i += 1;
    }
    templated.then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_keys() {
        assert_eq!(
            template_key("std::vector<Item<0> >::_M_realloc_insert<const Item<0>&>").as_deref(),
            Some("std::vector<...>::_M_realloc_insert<...>")
        );
        assert_eq!(template_key("main"), None);
        assert_eq!(
            template_key("Item<3>::operator<").as_deref(),
            Some("Item<...>::operator<")
        );
        assert_eq!(
            template_key("std::operator<< <char>").as_deref(),
            Some("std::operator<< <...>")
        );
    }

    #[test]
    fn clone_suffixes() {
        assert_eq!(
            strip_clone_suffix("_ZN3fmt6detail13format_dragonE.isra.0"),
            "_ZN3fmt6detail13format_dragonE"
        );
        assert_eq!(strip_clone_suffix("foo"), "foo");
        assert_eq!(strip_clone_suffix("foo.constprop.0.isra.0"), "foo");
        assert_eq!(strip_clone_suffix("f<Args ...>::g"), "f<Args ...>::g");
        assert_eq!(
            strip_clone_suffix("f<Args ...>::g.part.0"),
            "f<Args ...>::g"
        );
        assert_eq!(strip_clone_suffix("f<1.5e+0>"), "f<1.5e+0>");
    }
}
