// SPDX-License-Identifier: Apache-2.0
//
// Time of functions across translation units: the front end's in their bodies
// and that of the optimization passes.
//
// The same function is often compiled by many units: inline functions and
// template instances (vague linkage) are compiled by every unit that uses
// them, and the linker keeps one copy. Aggregating by function identity shows
// in how many units each was processed and what that took, which explicit
// instantiation (`extern template`), moving definitions out of headers, or
// using a library in its compiled rather than header-only form changes.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::invocation::{BodyKind, Function, Invocation};
use crate::paths::Project;
use crate::strings::Strings;

/// The functions of a build.
#[derive(Debug, Clone, Serialize)]
pub struct Functions {
    /// By the front end's and optimization time.
    pub groups: Vec<GroupTotal>,
    /// Names without clone suffixes, files as shown, and the identities of
    /// those that some unit optimizes or processes the body of: what `rows`
    /// refer to.
    #[serde(skip)]
    pub names: Vec<String>,
    #[serde(skip)]
    pub files: Vec<String>,
    #[serde(skip)]
    pub keys: Vec<String>,
    /// The names of `groups` in their order, then of the templates that only
    /// have definitions.
    #[serde(skip)]
    pub group_names: Vec<String>,
    /// Parallel to the records' functions.
    #[serde(skip)]
    pub rows: Vec<Vec<Row>>,
    /// Parallel to `keys`; None for those without a body.
    #[serde(skip)]
    pub bodies: Vec<Option<Bodies>>,
    /// Parallel to `keys`: what they were compiled to, over all units.
    #[serde(skip)]
    pub code: Vec<CodeTotal>,
    /// What inlining left of one function in another, over all units: of
    /// the instructions of `into`, those of `from`, the outermost function
    /// inlined that an instruction is of.
    #[serde(skip)]
    pub inlinings: Vec<Inlining>,
}

/// What inlining left of one function (by key) in another, over all units.
#[derive(Debug, Clone, Copy)]
pub struct Inlining {
    pub into: u32,
    pub from: u32,
    pub copies: u64,
    pub insns: u64,
    pub units: u32,
}

/// What a function was compiled to over all units: its instructions, in how
/// many units; and the copies of its body that inlining left in others,
/// their instructions, in how many units.
#[derive(Debug, Clone, Copy, Default)]
pub struct CodeTotal {
    pub insns: u64,
    pub units: u32,
    /// Of its instructions, those of functions inlined into it.
    pub of_inlined: u64,
    pub inlined_copies: u64,
    pub inlined_insns: u64,
    pub inlined_units: u32,
}

/// What a function of a record is.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub name: u32,
    pub group: u32,
    pub file: Option<u32>,
    /// Of one that the unit optimizes or processes the body of (but a
    /// template's definition).
    pub key: Option<u32>,
}

/// The front end's time in the bodies of a function over all units, also those
/// not optimizing it, and in how many.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bodies {
    pub ns: u64,
    pub units: u32,
}

/// Functions grouped for reading: the instances of one template, identified
/// by its name with template arguments collapsed ("std::vector<...>::push_back"),
/// or a single non-template function. Also those that no unit optimizes.
#[derive(Debug, Clone, Default, Serialize)]
pub struct GroupTotal {
    /// Template key, or the function's name.
    pub name: String,
    pub is_template: bool,
    pub file: Option<String>,
    /// Units with a body of it or optimizing it.
    pub units: usize,
    /// Distinct functions (template instances) that some unit optimizes.
    pub instances: usize,
    /// Optimization.
    pub passes_ns: u64,
    /// The front end's time in the bodies of its functions; not in a
    /// template's definition.
    pub front_end_ns: u64,
    /// The part of both times in functions that several units process.
    pub in_several_ns: u64,
    /// Of one that no unit optimizes: the front end's time in each unit.
    #[serde(skip)]
    pub by_unit: Vec<(u32, u64)>,
}

impl GroupTotal {
    pub fn time_ns(&self) -> u64 {
        self.passes_ns + self.front_end_ns
    }
}

/// Time in some units, of a function in a group.
struct Total {
    group: u32,
    ns: u64,
    units: HashSet<u32>,
}

impl Total {
    fn new(group: u32) -> Self {
        Total {
            group,
            ns: 0,
            units: HashSet::new(),
        }
    }

    fn add(&mut self, unit: u32, ns: u64) {
        self.ns += ns;
        self.units.insert(unit);
    }
}

pub fn analyze(records: &[Invocation], project: &Project) -> Functions {
    let mut names = Strings::default();
    let mut files = Strings::default();
    let mut keys = Strings::default();
    let mut group_names = Strings::default();
    let mut groups: Vec<GroupTotal> = Vec::new();
    // The front end's time in each unit, also of those that only optimize.
    let mut group_units: Vec<HashMap<u32, u64>> = Vec::new();
    // The group of each name.
    let mut group_of: Vec<u32> = Vec::new();
    // Functions by their identity: their optimization and their bodies.
    let mut optimized: HashMap<u32, Total> = HashMap::new();
    let mut bodies: HashMap<u32, Total> = HashMap::new();
    let mut code: HashMap<u32, (CodeTotal, HashSet<u32>, HashSet<u32>)> = HashMap::new();
    let mut inlinings: HashMap<(u32, u32), (u64, u64, HashSet<u32>)> = HashMap::new();
    let mut rows: Vec<Vec<Row>> = Vec::with_capacity(records.len());
    for (unit, r) in records.iter().enumerate() {
        let unit = unit as u32;
        // The same names and paths come up again and again.
        let mut shown: HashMap<&str, u32> = HashMap::new();
        let mut of_unit = Vec::with_capacity(r.functions.list.len());
        for f in r.functions.iter() {
            let file = f.file.map(|path| {
                *shown
                    .entry(path)
                    .or_insert_with(|| files.number(&project.display(&r.process.cwd, path)))
            });
            let name = names.number(strip_clone_suffix(f.name));
            if name as usize == group_of.len() {
                let (key, is_template) = group_key(&names.table[name as usize]);
                let group = group_names.number(&key);
                if group as usize == groups.len() {
                    groups.push(GroupTotal {
                        name: key,
                        is_template,
                        ..Default::default()
                    });
                    group_units.push(HashMap::new());
                }
                group_of.push(group);
            }
            let group = group_of[name as usize];
            let body = f.body.filter(|b| b.kind != BodyKind::Template);
            let key = (f.passes_ns > 0 || body.is_some()).then(|| {
                let file = file.map(|id| files.table[id as usize].as_str());
                keys.number(&identity(&f, file))
            });
            of_unit.push(Row {
                name,
                group,
                file,
                key,
            });
            if key.is_none() {
                continue;
            }
            let g = &mut groups[group as usize];
            let front = group_units[group as usize].entry(unit).or_default();
            // Where it is defined, of one that is declared elsewhere first.
            if g.file.is_none() || (key.is_some() && g.passes_ns == 0) {
                let path = file.map(|id| files.table[id as usize].clone());
                g.file = path.or(g.file.take());
            }
            let key = key.unwrap_or_default();
            if f.code != Default::default() {
                let (total, units, inlined) = code.entry(key).or_default();
                total.insns += f.code.insns;
                total.inlined_copies += f.code.inlined_copies;
                total.inlined_insns += f.code.inlined_insns;
                if f.code.insns > 0 {
                    units.insert(unit);
                }
                if f.code.inlined_copies > 0 {
                    inlined.insert(unit);
                }
            }
            if f.passes_ns > 0 {
                g.passes_ns += f.passes_ns;
                // Clones of a function (".isra", ".part", ...) add up.
                let total = optimized.entry(key).or_insert_with(|| Total::new(group));
                total.add(unit, f.passes_ns);
            }
            if let Some(b) = body {
                g.front_end_ns += b.self_ns;
                *front += b.self_ns;
                let total = bodies.entry(key).or_insert_with(|| Total::new(group));
                total.add(unit, b.self_ns);
            }
        }
        // What was inlined into each: by the functions' keys.
        for (f, row) in r.functions.iter().zip(&of_unit) {
            let Some(into) = row.key else { continue };
            for &(from, copies, insns) in f.inlined {
                let Some(from) = of_unit.get(from).and_then(|r| r.key) else {
                    continue;
                };
                let (c, i, units) = inlinings.entry((into, from)).or_default();
                *c += copies;
                *i += insns;
                units.insert(unit);
            }
        }
        rows.push(of_unit);
    }

    for t in bodies.values().chain(optimized.values()) {
        if t.units.len() > 1 {
            groups[t.group as usize].in_several_ns += t.ns;
        }
    }
    for t in optimized.values() {
        groups[t.group as usize].instances += 1;
    }
    for (g, units) in groups.iter_mut().zip(group_units) {
        g.units = units.len();
        if g.passes_ns == 0 {
            g.by_unit = units.into_iter().collect();
            g.by_unit.sort_unstable();
        }
    }

    // Templates that only have definitions come last, and are no groups.
    let mut order: Vec<u32> = (0..groups.len() as u32).collect();
    let rank = |g: &GroupTotal| (g.units == 0, std::cmp::Reverse(g.time_ns()));
    order.sort_by(|&a, &b| {
        let (a, b) = (&groups[a as usize], &groups[b as usize]);
        rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name))
    });
    let mut position = vec![0; order.len()];
    for (to, &from) in order.iter().enumerate() {
        position[from as usize] = to as u32;
    }
    for row in rows.iter_mut().flatten() {
        row.group = position[row.group as usize];
    }
    let mut groups: Vec<GroupTotal> = order
        .iter()
        .map(|&from| std::mem::take(&mut groups[from as usize]))
        .collect();
    let group_names = groups.iter().map(|g| g.name.clone()).collect();
    groups.retain(|g| g.units > 0);

    let mut code_totals: Vec<CodeTotal> = (0..keys.table.len() as u32)
        .map(|k| {
            code.get(&k)
                .map_or_else(CodeTotal::default, |(total, units, inlined)| CodeTotal {
                    units: units.len() as u32,
                    inlined_units: inlined.len() as u32,
                    ..*total
                })
        })
        .collect();
    for (&(into, _), &(_, insns, _)) in &inlinings {
        code_totals[into as usize].of_inlined += insns;
    }
    let mut inlinings: Vec<Inlining> = inlinings
        .into_iter()
        .map(|((into, from), (copies, insns, units))| Inlining {
            into,
            from,
            copies,
            insns,
            units: units.len() as u32,
        })
        .collect();
    inlinings.sort_unstable_by_key(|i| (i.into, std::cmp::Reverse(i.insns), i.from));

    Functions {
        groups,
        names: names.table,
        files: files.table,
        bodies: (0..keys.table.len() as u32)
            .map(|k| {
                let t = bodies.get(&k)?;
                Some(Bodies {
                    ns: t.ns,
                    units: t.units.len() as u32,
                })
            })
            .collect(),
        code: code_totals,
        inlinings,
        keys: keys.table,
        group_names,
        rows,
    }
}

pub fn group_key(name: &str) -> (String, bool) {
    match template_key(name) {
        Some(key) => (key, true),
        None => (name.to_owned(), false),
    }
}

/// The same function in different units. Those that every user compiles
/// (inline functions, instances) are told by their mangled names; others by
/// where they are defined, too: internal ones, and those of different programs
/// (main).
pub fn identity(f: &Function, file: Option<&str>) -> String {
    let base = match (f.identity, f.asm_name) {
        (Some(identity), _) => format!("#{identity:016x}"),
        (None, Some(asm)) => strip_clone_suffix(asm).to_owned(),
        (None, None) => strip_clone_suffix(f.name).to_owned(),
    };
    // An instance that is instantiated explicitly is not COMDAT there; one
    // that is not emitted is not either.
    if f.comdat || (f.public && (f.everywhere || template_key(f.name).is_some())) {
        base
    } else {
        format!("{base}@{}:{}", file.unwrap_or("?"), f.line)
    }
}

/// GCC names clones "<name>.isra.0", "<name>.constprop.1", "<name>.part.0",
/// "<name>.cold". A '.' can be in a name, too, as of an ellipsis or a number.
pub fn strip_clone_suffix(name: &str) -> &str {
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
    use crate::invocation::test_record;

    /// Name, mangled name, flags, optimization time, kind and time of the body.
    /// One that is not optimized has no mangled name; all have an identity
    /// made of it here.
    type Fn = (&'static str, &'static str, u8, u64, Option<(u8, u64)>);

    fn id(mangled: &str) -> u64 {
        mangled
            .bytes()
            .fold(7, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)))
    }

    fn key(mangled: &str) -> String {
        format!("#{:016x}", id(mangled))
    }

    fn functions(units: &[&[Fn]]) -> Functions {
        let records: Vec<Invocation> = units
            .iter()
            .map(|fns| {
                let optimized = |f: &&Fn| f.3 > 0 && !f.1.is_empty();
                let list: Vec<_> = fns
                    .iter()
                    .map(|f| serde_json::json!([f.0, optimized(&f).then_some(f.1), 0, 1, f.3, f.2]))
                    .collect();
                let identities: Vec<_> = fns
                    .iter()
                    .map(|f| (!f.1.is_empty()).then(|| id(strip_clone_suffix(f.1))))
                    .collect();
                let bodies: Vec<_> = fns
                    .iter()
                    .map(|f| f.4.map(|(kind, ns)| (kind, 0, ns, ns, 0)))
                    .collect();
                test_record(serde_json::json!({
                    "process": {"pid": 1, "ppid": 0, "cwd": "/p", "argv": []},
                    "functions": {"list": list, "files": ["/p/a.h"], "passes": vec![[0; 0]; fns.len()], "bodies": bodies, "requests": vec![-1; fns.len()], "identities": identities, "code": vec![serde_json::Value::Null; fns.len()], "inlined": vec![serde_json::json!([]); fns.len()]},
                }))
            })
            .collect();
        analyze(
            &records,
            &Project::new(std::path::Path::new("/p"), Default::default()),
        )
    }

    #[test]
    fn groups_of_several_units() {
        const COMDAT: u8 = 1;
        const PUBLIC: u8 = 2;
        const EVERYWHERE: u8 = 8;
        let f = functions(&[
            &[
                ("f<int>", "_Zfi", COMDAT, 100, Some((0, 7))),
                ("f<char>", "_Zfc", COMDAT, 30, Some((0, 5))),
                // A template's definition counts for no group.
                ("f<T>", "", 0, 0, Some((1, 1000))),
                ("only<T>", "", 0, 0, Some((1, 1000))),
                ("g", "_Zg", 0, 10, None),
            ],
            &[
                ("f<int>", "_Zfi.isra.0", COMDAT, 50, Some((0, 8))),
                // Not optimized here: told by its mangled name all the same.
                ("f<char>", "_Zfc", PUBLIC | EVERYWHERE, 0, Some((0, 2))),
                // With internal linkage, at the same place.
                ("g", "_Zg", 0, 20, None),
                ("h", "_Zh", 0, 0, Some((2, 3))),
            ],
        ]);
        let names: Vec<&str> = f.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["f<...>", "g", "h"]);
        assert_eq!(f.group_names, ["f<...>", "g", "h", "only<...>"]);
        let g = &f.groups[0];
        assert_eq!((g.passes_ns, g.front_end_ns), (180, 22));
        assert_eq!((g.units, g.instances), (2, 2));
        // f<int> is optimized by both and both have the bodies.
        assert_eq!(g.in_several_ns, 150 + 22);
        assert_eq!(g.file.as_deref(), Some("a.h"));
        assert_eq!(g.by_unit, []);
        assert_eq!((f.groups[1].units, f.groups[1].in_several_ns), (2, 30));
        assert_eq!(f.groups[2].by_unit, [(1, 3)]);
        // Over all units, also the one that does not optimize it.
        let bodies: HashMap<&str, (u64, u32)> = std::iter::zip(&f.keys, &f.bodies)
            .filter_map(|(k, b)| b.map(|b| (k.as_str(), (b.ns, b.units))))
            .collect();
        let h = format!("{}@a.h:1", key("_Zh"));
        let expected = [(key("_Zfi"), (15, 2)), (key("_Zfc"), (7, 2)), (h, (3, 1))];
        let expected: HashMap<&str, (u64, u32)> =
            expected.iter().map(|(k, b)| (k.as_str(), *b)).collect();
        assert_eq!(bodies, expected);
        // Rows refer to the groups in their order.
        let group = |u: usize, i: usize| &f.group_names[f.rows[u][i].group as usize];
        assert_eq!(group(0, 3), "only<...>");
        assert_eq!(group(1, 3), "h");
    }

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
