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

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::causes::display_path;
use crate::invocation::{BodyKind, Function, Invocation};

/// One function, summed over the units that compiled it.
#[derive(Debug, Clone, Serialize)]
pub struct FunctionTotal {
    pub name: String,
    /// Identity across units: the mangled name without clone suffixes
    /// (".isra.0", ".constprop.0", ...), plus the definition site for
    /// functions with internal linkage.
    pub key: String,
    /// "file:line" of the definition, relative to the project root when below.
    pub location: String,
    /// Defined below the project root.
    pub in_project: bool,
    pub units: usize,
    pub passes_ns: u64,
    /// passes_ns weighted by each unit's share of the build's wall time.
    pub impact_ns: u64,
    pub comdat: bool,
}

/// Functions grouped for reading: the instances of one template, identified
/// by its name with template arguments collapsed ("std::vector<...>::push_back"),
/// or a single non-template function.
#[derive(Debug, Clone, Serialize)]
pub struct GroupTotal {
    /// Template key, or the function's name.
    pub name: String,
    pub is_template: bool,
    pub file: String,
    pub in_project: bool,
    /// Units with a body of it or optimizing it.
    pub units: usize,
    /// Distinct functions (template instances) that some unit optimizes.
    pub instances: usize,
    /// Instance compilations, counting each unit's copy.
    pub compilations: usize,
    /// Optimization.
    pub passes_ns: u64,
    /// The front end's time in the bodies of its functions, in how many of
    /// them; not in a template's definition.
    pub front_end_ns: u64,
    pub bodies: usize,
    /// The part of both times in functions that several units process.
    pub in_several_ns: u64,
    pub impact_ns: u64,
}

impl GroupTotal {
    pub fn time_ns(&self) -> u64 {
        self.passes_ns + self.front_end_ns
    }
}

/// Optimization time of the code a file defines.
#[derive(Debug, Clone, Serialize)]
pub struct FileTotal {
    pub file: String,
    pub in_project: bool,
    pub units: usize,
    pub functions: usize,
    pub passes_ns: u64,
    /// The part of passes_ns in functions that several units optimize.
    pub in_several_ns: u64,
    pub impact_ns: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Functions {
    /// Sorted by passes_ns.
    pub functions: Vec<FunctionTotal>,
    /// Also those that no unit optimizes; sorted by the front end's and
    /// optimization time.
    pub groups: Vec<GroupTotal>,
    /// Sorted by passes_ns.
    pub files: Vec<FileTotal>,
}

pub fn analyze(records: &[Invocation], root: &Path, share_factor: &[f64]) -> Functions {
    struct Acc {
        name: String,
        location: String,
        in_project: bool,
        comdat: bool,
        per_unit: HashMap<usize, u64>,
        impact: f64,
    }
    let mut by_key: HashMap<String, Acc> = HashMap::new();
    for (unit, r) in records.iter().enumerate() {
        for f in r.functions.iter() {
            if f.passes_ns == 0 {
                continue;
            }
            let file = f.file.map(|file| display_path(&r.process.cwd, file, root));
            let key = identity(&f, file.as_deref());
            let acc = by_key.entry(key).or_insert_with(|| Acc {
                name: strip_clone_suffix(f.name).to_owned(),
                location: match &file {
                    Some(file) => format!("{file}:{}", f.line),
                    None => String::new(),
                },
                in_project: file.as_deref().is_some_and(|p| !Path::new(p).is_absolute()),
                comdat: f.comdat,
                per_unit: HashMap::new(),
                impact: 0.0,
            });
            // Clones of a function (".isra", ".part", ...) add up.
            *acc.per_unit.entry(unit).or_default() += f.passes_ns;
            acc.impact += f.passes_ns as f64 * share_factor[unit];
        }
    }

    let mut functions: Vec<FunctionTotal> = by_key
        .into_iter()
        .map(|(key, acc)| {
            let units = acc.per_unit.len();
            let passes_ns: u64 = acc.per_unit.values().sum();
            FunctionTotal {
                name: acc.name,
                key,
                location: acc.location,
                in_project: acc.in_project,
                units,
                passes_ns,
                impact_ns: acc.impact as u64,
                comdat: acc.comdat,
            }
        })
        .collect();
    functions.sort_by(|a, b| {
        b.passes_ns
            .cmp(&a.passes_ns)
            .then_with(|| a.key.cmp(&b.key))
    });

    let mut templates: HashMap<String, GroupTotal> = HashMap::new();
    let mut template_units: HashMap<String, std::collections::HashSet<usize>> = HashMap::new();
    let mut files: HashMap<String, FileTotal> = HashMap::new();
    let mut file_units: HashMap<String, std::collections::HashSet<usize>> = HashMap::new();
    // The front end's time in functions: a function that is not optimized has
    // no linkage or mangled name, so it is told by its name, file and line.
    type Place<'a> = (&'a str, String, i64);
    let mut places: HashMap<Place, (u64, std::collections::HashSet<usize>)> = HashMap::new();
    // The same names and paths come up again and again.
    let mut group_of: HashMap<&str, (String, bool)> = HashMap::new();
    // Units per function are needed for the unit sets; recompute from records.
    for (unit, r) in records.iter().enumerate() {
        let mut shown: HashMap<&str, String> = HashMap::new();
        for f in r.functions.iter() {
            let body = f.body.filter(|b| b.kind != BodyKind::Template);
            if f.passes_ns == 0 && body.is_none() {
                continue;
            }
            let file = f.file.map_or("", |file| {
                shown
                    .entry(file)
                    .or_insert_with(|| display_path(&r.process.cwd, file, root))
            });
            let in_project = !file.is_empty() && !Path::new(file).is_absolute();
            let name = strip_clone_suffix(f.name);
            {
                let (key, is_template) = group_of.entry(name).or_insert_with(|| group_key(name));
                if !templates.contains_key(key.as_str()) {
                    templates.insert(
                        key.clone(),
                        GroupTotal {
                            name: key.clone(),
                            is_template: *is_template,
                            file: file.to_owned(),
                            in_project,
                            units: 0,
                            instances: 0,
                            compilations: 0,
                            passes_ns: 0,
                            front_end_ns: 0,
                            bodies: 0,
                            in_several_ns: 0,
                            impact_ns: 0,
                        },
                    );
                    template_units.insert(key.clone(), Default::default());
                }
                let t = templates.get_mut(key.as_str()).unwrap();
                if f.passes_ns > 0 {
                    t.compilations += 1;
                    t.passes_ns += f.passes_ns;
                    t.impact_ns += (f.passes_ns as f64 * share_factor[unit]) as u64;
                }
                if let Some(b) = body {
                    t.front_end_ns += b.self_ns;
                    t.bodies += 1;
                    let place = places.entry((name, file.to_owned(), f.line)).or_default();
                    place.0 += b.self_ns;
                    place.1.insert(unit);
                }
                template_units.get_mut(key.as_str()).unwrap().insert(unit);
            }
            if f.passes_ns == 0 {
                continue;
            }
            let ft = files.entry(file.to_owned()).or_insert_with(|| FileTotal {
                file: file.to_owned(),
                in_project,
                units: 0,
                functions: 0,
                passes_ns: 0,
                in_several_ns: 0,
                impact_ns: 0,
            });
            ft.passes_ns += f.passes_ns;
            ft.impact_ns += (f.passes_ns as f64 * share_factor[unit]) as u64;
            file_units.entry(file.to_owned()).or_default().insert(unit);
        }
    }
    for ((name, _, _), (ns, units)) in &places {
        if units.len() > 1
            && let Some(t) = templates.get_mut(&group_key(name).0)
        {
            t.in_several_ns += ns;
        }
    }
    // Distinct instances and what several units optimize come from the
    // per-function totals (of functions that were optimized).
    for f in functions.iter().filter(|f| f.passes_ns > 0) {
        if let Some(t) = templates.get_mut(&group_key(&f.name).0) {
            t.instances += 1;
            if f.units > 1 {
                t.in_several_ns += f.passes_ns;
            }
        }
        let file = f.location.rsplit_once(':').map_or("", |(file, _)| file);
        if let Some(ft) = files.get_mut(file) {
            ft.functions += 1;
            if f.units > 1 {
                ft.in_several_ns += f.passes_ns;
            }
        }
    }
    for (key, units) in template_units {
        if let Some(t) = templates.get_mut(&key) {
            t.units = units.len();
        }
    }
    for (file, units) in file_units {
        if let Some(ft) = files.get_mut(&file) {
            ft.units = units.len();
        }
    }
    let mut groups: Vec<GroupTotal> = templates.into_values().collect();
    groups.sort_by(|a, b| {
        b.time_ns()
            .cmp(&a.time_ns())
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut files: Vec<FileTotal> = files.into_values().filter(|f| !f.file.is_empty()).collect();
    files.sort_by(|a, b| {
        b.passes_ns
            .cmp(&a.passes_ns)
            .then_with(|| a.file.cmp(&b.file))
    });

    Functions {
        functions,
        groups,
        files,
    }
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
/// "<name>.cold"; mangled names never contain '.'.
pub(crate) fn strip_clone_suffix(name: &str) -> &str {
    name.split_once('.').map_or(name, |(base, _)| base)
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
    }
}
