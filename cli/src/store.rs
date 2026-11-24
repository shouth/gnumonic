// SPDX-License-Identifier: Apache-2.0
//
// The packed session store: all records of a session in one compressed file.
//
// The plugin writes one record per compiler process (inv/*.json), which keeps
// parallel compiles independent and a crash from corrupting anything. Those
// records repeat the same strings in every unit (the functions of shared
// headers, header paths), so after the build the CLI packs them into one
// store: every string once in a shared table, rows as named columns, gzip
// compressed. On fmt's tests (52 units) this takes 21.5 MB of records to
// about 2.6 MB.
//
// Loading a store gives back the records, so analyses work on either.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::invocation::{
    Diagnostics, FunctionRow, FunctionTable, GcStats, GccInfo, IncludedFile, Includes, Invocation,
    MemoryInfo, Own, PassStat, PhaseMarks, ProcessInfo, RawTimevars, Status, TimeInfo, Timevar,
    UnitInfo,
};

pub const STORE_SCHEMA: &str = "gnumonic.store/2";
pub const STORE_FILE: &str = "data.json.gz";

/// String table index; -1 for none.
type Sid = i64;

#[derive(Serialize, Deserialize)]
struct Store {
    schema: String,
    strings: Vec<String>,
    units: Vec<UnitRow>,
    functions: FunctionColumns,
    function_passes: FunctionPassColumns,
    bodies: BodyColumns,
    includes: IncludeColumns,
    /// Size of each included file, by path.
    include_bytes: Vec<(Sid, u64)>,
    passes: PassColumns,
    timevars: TimevarColumns,
    /// Records that could not be read when packing; kept in inv/.
    unreadable: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct UnitRow {
    gcc: GccInfo,
    pid: i64,
    ppid: i64,
    cwd: Sid,
    argv: Vec<Sid>,
    unit: UnitInfo,
    time: TimeInfo,
    memory: MemoryInfo,
    gc: GcStats,
    own: Own,
    phase_marks: PhaseMarks,
    status: Status,
    diagnostics: Diagnostics,
    has_includes: bool,
    has_timevars: bool,
}

/// Columns of equal length; `unit` is the index into `units`.
#[derive(Serialize, Deserialize, Default)]
struct FunctionColumns {
    unit: Vec<u32>,
    name: Vec<Sid>,
    asm_name: Vec<Sid>,
    file: Vec<Sid>,
    line: Vec<i64>,
    passes_ns: Vec<u64>,
    flags: Vec<u8>,
}

/// The front end's time in function bodies: `function` is the row in
/// `functions`.
#[derive(Serialize, Deserialize, Default)]
struct BodyColumns {
    function: Vec<u32>,
    kind: Vec<u8>,
    clone: Vec<u8>,
    inclusive_ns: Vec<u64>,
    self_ns: Vec<u64>,
}

/// The self time of each pass run on each function: `function` is the row in
/// `functions`, `pass` the index into that unit's passes (in record order).
#[derive(Serialize, Deserialize, Default)]
struct FunctionPassColumns {
    function: Vec<u32>,
    pass: Vec<u32>,
    self_ns: Vec<u64>,
}

#[derive(Serialize, Deserialize, Default)]
struct IncludeColumns {
    unit: Vec<u32>,
    file: Vec<Sid>,
    /// Index of the parent node within the same unit, -1 for the main file.
    parent: Vec<i64>,
    preprocess_ns: Vec<u64>,
    /// The #include directives.
    directives: DirectiveColumns,
}

/// `includer` and `target` are node indices within the unit (-1: the main
/// file, or nothing entered).
#[derive(Serialize, Deserialize, Default)]
struct DirectiveColumns {
    unit: Vec<u32>,
    includer: Vec<i64>,
    directive: Vec<Sid>,
    name: Vec<Sid>,
    angle: Vec<u8>,
    line: Vec<i64>,
    target: Vec<i64>,
    /// The file it names, -1 if not known.
    file: Vec<Sid>,
}

#[derive(Serialize, Deserialize, Default)]
struct PassColumns {
    unit: Vec<u32>,
    name: Vec<Sid>,
    kind: Vec<Sid>,
    list: Vec<Sid>,
    /// Enclosing instance (index among the unit's passes).
    parent: Vec<i64>,
    instance: Vec<i64>,
    gc_ns: Vec<u64>,
    count: Vec<u64>,
    inclusive_ns: Vec<u64>,
    self_ns: Vec<u64>,
}

#[derive(Serialize, Deserialize, Default)]
struct TimevarColumns {
    unit: Vec<u32>,
    name: Vec<Sid>,
    /// Index of the parent row within the same unit, -1 for top level.
    parent: Vec<i64>,
    wall_ns: Vec<u64>,
    ggc_bytes: Vec<u64>,
}

#[derive(Default)]
struct Strings {
    table: Vec<String>,
    index: HashMap<String, Sid>,
}

impl Strings {
    fn id(&mut self, s: &str) -> Sid {
        if let Some(&id) = self.index.get(s) {
            return id;
        }
        let id = self.table.len() as Sid;
        self.table.push(s.to_owned());
        self.index.insert(s.to_owned(), id);
        id
    }

    fn opt(&mut self, s: Option<&str>) -> Sid {
        s.map_or(-1, |s| self.id(s))
    }
}

impl Store {
    fn push_functions(&mut self, u: u32, r: &Invocation, strings: &mut Strings) {
        let f = &mut self.functions;
        for (i, function) in r.functions.list.iter().enumerate() {
            let row = f.unit.len() as u32;
            for &(pass, ns) in &r.functions.passes[i] {
                self.function_passes.function.push(row);
                self.function_passes.pass.push(pass as u32);
                self.function_passes.self_ns.push(ns);
            }
            f.unit.push(u);
            if let Some((kind, clone, inclusive, own)) = r.functions.bodies[i] {
                let b = &mut self.bodies;
                b.function.push(row);
                b.kind.push(kind);
                b.clone.push(clone);
                b.inclusive_ns.push(inclusive);
                b.self_ns.push(own);
            }
            f.name.push(strings.id(&function.name));
            f.asm_name.push(strings.opt(function.asm_name.as_deref()));
            let path = usize::try_from(function.file)
                .ok()
                .and_then(|i| r.functions.files.get(i));
            f.file.push(strings.opt(path.map(String::as_str)));
            f.line.push(function.line);
            f.passes_ns.push(function.passes_ns);
            f.flags.push(function.flags);
        }
    }

    fn push_includes(
        &mut self,
        u: u32,
        r: &Invocation,
        strings: &mut Strings,
        include_bytes: &mut HashMap<Sid, u64>,
    ) {
        if let Some(inc) = &r.includes {
            for &(file, parent, ns) in &inc.nodes {
                let Some(f) = inc.files.get(file) else {
                    continue;
                };
                let sid = strings.id(&f.path);
                if let Some(b) = f.bytes {
                    include_bytes.insert(sid, b);
                }
                self.includes.unit.push(u);
                self.includes.file.push(sid);
                self.includes.parent.push(parent);
                self.includes.preprocess_ns.push(ns);
            }
            let d = &mut self.includes.directives;
            for (i, (includer, directive, name, angle, line, target)) in
                inc.directives.iter().enumerate()
            {
                d.unit.push(u);
                d.includer.push(*includer);
                d.directive.push(strings.id(directive));
                d.name.push(strings.id(name));
                d.angle.push(*angle);
                d.line.push(*line);
                d.target.push(*target);
                let file = usize::try_from(inc.directive_files[i])
                    .ok()
                    .and_then(|f| inc.files.get(f));
                let sid = strings.opt(file.map(|f| f.path.as_str()));
                if let Some(bytes) = file.and_then(|f| f.bytes) {
                    include_bytes.insert(sid, bytes);
                }
                d.file.push(sid);
            }
        }
    }

    fn push_passes(&mut self, u: u32, r: &Invocation, strings: &mut Strings) {
        let p = &mut self.passes;
        for pass in &r.passes {
            p.unit.push(u);
            p.name.push(strings.id(&pass.name));
            p.kind.push(strings.id(&pass.kind));
            p.list.push(strings.id(&pass.list));
            p.parent.push(pass.parent);
            p.instance.push(pass.instance);
            p.gc_ns.push(pass.gc_ns);
            p.count.push(pass.count);
            p.inclusive_ns.push(pass.inclusive_ns);
            p.self_ns.push(pass.self_ns);
        }
    }

    fn push_timevars(&mut self, u: u32, timevars: &[Timevar], strings: &mut Strings) {
        let mut push_timevar = |t: &Timevar, parent: i64, rows: &mut i64| -> i64 {
            let tv = &mut self.timevars;
            tv.unit.push(u);
            tv.name.push(strings.id(&t.name));
            tv.parent.push(parent);
            tv.wall_ns.push(t.wall_ns);
            tv.ggc_bytes.push(t.ggc_bytes);
            *rows += 1;
            *rows - 1
        };
        let mut rows = 0i64;
        for t in timevars {
            let index = push_timevar(t, -1, &mut rows);
            for c in &t.children {
                push_timevar(c, index, &mut rows);
            }
        }
    }

    fn string(&self, id: Sid) -> String {
        usize::try_from(id)
            .ok()
            .and_then(|i| self.strings.get(i))
            .cloned()
            .unwrap_or_default()
    }

    fn read_functions(&self, records: &mut [Invocation]) {
        // Functions, rebuilding each unit's file table.
        let f = &self.functions;
        let mut file_index: Vec<HashMap<Sid, i64>> = vec![HashMap::new(); records.len()];
        // Each row's index in its unit's function list.
        let mut local = vec![0usize; f.unit.len()];
        for i in 0..f.unit.len() {
            let u = f.unit[i] as usize;
            let Some(r) = records.get_mut(u) else {
                continue;
            };
            let file = if f.file[i] < 0 {
                -1
            } else {
                *file_index[u].entry(f.file[i]).or_insert_with(|| {
                    r.functions.files.push(self.string(f.file[i]));
                    r.functions.files.len() as i64 - 1
                })
            };
            local[i] = r.functions.list.len();
            r.functions.list.push(FunctionRow {
                name: self.string(f.name[i]),
                asm_name: (f.asm_name[i] >= 0).then(|| self.string(f.asm_name[i])),
                file,
                line: f.line[i],
                passes_ns: f.passes_ns[i],
                flags: f.flags[i],
            });
        }

        // Pass times and bodies of functions.
        for r in records.iter_mut() {
            r.functions.passes = vec![Vec::new(); r.functions.list.len()];
            r.functions.bodies = vec![None; r.functions.list.len()];
        }
        let b = &self.bodies;
        for i in 0..b.function.len() {
            let row = b.function[i] as usize;
            let Some(r) = f.unit.get(row).and_then(|&u| records.get_mut(u as usize)) else {
                continue;
            };
            if let Some(body) = r.functions.bodies.get_mut(local[row]) {
                *body = Some((b.kind[i], b.clone[i], b.inclusive_ns[i], b.self_ns[i]));
            }
        }
        let fp = &self.function_passes;
        for i in 0..fp.function.len() {
            let row = fp.function[i] as usize;
            let Some(r) = f.unit.get(row).and_then(|&u| records.get_mut(u as usize)) else {
                continue;
            };
            if let Some(list) = r.functions.passes.get_mut(local[row]) {
                list.push((fp.pass[i] as usize, fp.self_ns[i]));
            }
        }
    }

    fn read_includes(&self, records: &mut [Invocation]) {
        let bytes: HashMap<Sid, u64> = self.include_bytes.iter().copied().collect();
        let inc = &self.includes;
        let mut include_index: Vec<HashMap<Sid, usize>> = vec![HashMap::new(); records.len()];
        let mut include_file = |u: usize, includes: &mut Includes, sid: Sid| -> usize {
            *include_index[u].entry(sid).or_insert_with(|| {
                includes.files.push(IncludedFile {
                    path: self.string(sid),
                    bytes: bytes.get(&sid).copied(),
                });
                includes.files.len() - 1
            })
        };
        for i in 0..inc.unit.len() {
            let u = inc.unit[i] as usize;
            let Some(includes) = records.get_mut(u).and_then(|r| r.includes.as_mut()) else {
                continue;
            };
            let file = include_file(u, includes, inc.file[i]);
            includes
                .nodes
                .push((file, inc.parent[i], inc.preprocess_ns[i]));
        }
        let d = &inc.directives;
        for i in 0..d.unit.len() {
            if let Some(includes) = records
                .get_mut(d.unit[i] as usize)
                .and_then(|r| r.includes.as_mut())
            {
                includes.directives.push((
                    d.includer[i],
                    self.string(d.directive[i]),
                    self.string(d.name[i]),
                    d.angle[i],
                    d.line[i],
                    d.target[i],
                ));
                let file = if d.file[i] >= 0 {
                    include_file(d.unit[i] as usize, includes, d.file[i]) as i64
                } else {
                    -1
                };
                includes.directive_files.push(file);
            }
        }
    }

    fn read_passes(&self, records: &mut [Invocation]) {
        let p = &self.passes;
        for i in 0..p.unit.len() {
            if let Some(r) = records.get_mut(p.unit[i] as usize) {
                r.passes.push(PassStat {
                    name: self.string(p.name[i]),
                    kind: self.string(p.kind[i]),
                    list: self.string(p.list[i]),
                    parent: p.parent[i],
                    instance: p.instance[i],
                    gc_ns: p.gc_ns[i],
                    count: p.count[i],
                    inclusive_ns: p.inclusive_ns[i],
                    self_ns: p.self_ns[i],
                });
            }
        }
    }

    fn read_timevars(&self, records: &mut [Invocation]) {
        // Timevars: rows of a unit are consecutive, children after their parent.
        let tv = &self.timevars;
        let mut unit_rows: Vec<Vec<(i64, Timevar)>> = vec![Vec::new(); records.len()];
        for i in 0..tv.unit.len() {
            let u = tv.unit[i] as usize;
            if let Some(rows) = unit_rows.get_mut(u) {
                rows.push((
                    tv.parent[i],
                    Timevar {
                        name: self.string(tv.name[i]),
                        wall_ns: tv.wall_ns[i],
                        ggc_bytes: tv.ggc_bytes[i],
                        children: Vec::new(),
                    },
                ));
            }
        }
        for (u, rows) in unit_rows.into_iter().enumerate() {
            let mut top: Vec<Timevar> = Vec::new();
            let mut position: HashMap<i64, usize> = HashMap::new();
            for (index, (parent, timevar)) in rows.into_iter().enumerate() {
                if parent < 0 {
                    position.insert(index as i64, top.len());
                    top.push(timevar);
                } else if let Some(&p) = position.get(&parent) {
                    top[p].children.push(timevar);
                }
            }
            if let Some(RawTimevars::Normalized(t)) = records[u].timevars.as_mut() {
                *t = top;
            }
        }
    }
}

/// Pack records into the store file of `dir`.
pub fn write(dir: &Path, records: &[Invocation], unreadable: &[PathBuf]) -> Result<()> {
    let mut strings = Strings::default();
    let mut store = Store {
        schema: STORE_SCHEMA.to_owned(),
        strings: Vec::new(),
        units: Vec::with_capacity(records.len()),
        functions: FunctionColumns::default(),
        function_passes: FunctionPassColumns::default(),
        bodies: BodyColumns::default(),
        includes: IncludeColumns::default(),
        include_bytes: Vec::new(),
        passes: PassColumns::default(),
        timevars: TimevarColumns::default(),
        unreadable: unreadable
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect(),
    };
    let mut include_bytes: HashMap<Sid, u64> = HashMap::new();

    for (u, r) in records.iter().enumerate() {
        let u = u as u32;
        let timevars = r.timevars().unwrap_or_default();
        store.units.push(UnitRow {
            gcc: r.gcc.clone(),
            pid: r.process.pid,
            ppid: r.process.ppid,
            cwd: strings.id(&r.process.cwd),
            argv: r.process.argv.iter().map(|a| strings.id(a)).collect(),
            unit: r.unit.clone(),
            time: r.time.clone(),
            memory: r.memory.clone(),
            gc: r.gc.clone(),
            own: r.own.clone(),
            phase_marks: r.phase_marks.clone(),
            status: r.status.clone(),
            diagnostics: r.diagnostics.clone(),
            has_includes: r.includes.is_some(),
            has_timevars: r.timevars.is_some(),
        });

        store.push_functions(u, r, &mut strings);
        store.push_includes(u, r, &mut strings, &mut include_bytes);
        store.push_passes(u, r, &mut strings);
        store.push_timevars(u, &timevars, &mut strings);
    }

    let mut bytes: Vec<(Sid, u64)> = include_bytes.into_iter().collect();
    bytes.sort();
    store.include_bytes = bytes;
    store.strings = strings.table;

    let path = dir.join(STORE_FILE);
    let tmp = dir.join(format!("{STORE_FILE}.tmp"));
    {
        let file =
            fs::File::create(&tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
        let mut encoder = flate2::write::GzEncoder::new(
            std::io::BufWriter::new(file),
            flate2::Compression::default(),
        );
        serde_json::to_writer(&mut encoder, &store)?;
        encoder.finish()?.flush()?;
    }
    fs::rename(&tmp, &path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

/// Whether `dir` has a packed store.
pub fn exists(dir: &Path) -> bool {
    dir.join(STORE_FILE).is_file()
}

/// Load the records of a packed store, and the names of records that could
/// not be read when it was packed.
pub fn read(dir: &Path) -> Result<(Vec<Invocation>, Vec<PathBuf>)> {
    let path = dir.join(STORE_FILE);
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(
        fs::File::open(&path).with_context(|| format!("cannot open {}", path.display()))?,
    )
    .read_to_end(&mut data)
    .with_context(|| format!("cannot decompress {}", path.display()))?;
    let store: Store =
        serde_json::from_slice(&data).with_context(|| format!("invalid {}", path.display()))?;
    if store.schema != STORE_SCHEMA {
        bail!(
            "unsupported store schema {:?} (expected {STORE_SCHEMA:?})",
            store.schema
        );
    }
    let mut records: Vec<Invocation> = store
        .units
        .iter()
        .map(|u| Invocation {
            gcc: u.gcc.clone(),
            process: ProcessInfo {
                pid: u.pid,
                ppid: u.ppid,
                cwd: store.string(u.cwd),
                argv: u.argv.iter().map(|&a| store.string(a)).collect(),
            },
            unit: u.unit.clone(),
            time: u.time.clone(),
            memory: u.memory.clone(),
            gc: u.gc.clone(),
            own: u.own.clone(),
            phase_marks: u.phase_marks.clone(),
            timevars: u.has_timevars.then(|| RawTimevars::Normalized(Vec::new())),
            passes: Vec::new(),
            functions: FunctionTable::default(),
            includes: u.has_includes.then(|| Includes {
                files: Vec::new(),
                nodes: Vec::new(),
                directives: Vec::new(),
                directive_files: Vec::new(),
            }),
            status: u.status.clone(),
            diagnostics: u.diagnostics.clone(),
        })
        .collect();

    store.read_functions(&mut records);
    store.read_includes(&mut records);
    store.read_passes(&mut records);
    store.read_timevars(&mut records);

    let unreadable = store
        .unreadable
        .iter()
        .map(|name| dir.join("inv").join(name))
        .collect();
    Ok((records, unreadable))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invocation::test_record;

    fn sample() -> Invocation {
        test_record(serde_json::json!({
            "process": {"pid": 7, "ppid": 1, "cwd": "/b", "argv": ["cc1plus", "-O2", "/p/a.cc"]},
            "unit": {"main_input": "/p/a.cc"},
            "time": {"start_ns": 10, "end_ns": 90, "user_ns": 5, "sys_ns": 1},
            "memory": {"peak_rss_bytes": 1024},
            "gc": {"count": 2, "wall_ns": 3, "events": [[30, 1], [60, 2]]},
            "own": {"phases": [0, 2, 0, 0, 0, 1, 0, 0], "hooks": [["pass_end", 3, 1]]},
            "phase_marks": {"start_unit": 20, "first_pass": 50},
            "timevars": {"format": "gcc-json", "data": {"timevars": [
                {"name": "phase parsing", "elapsed": {"wall": 0.5, "ggc_mem": 10},
                 "children": [{"name": "template instantiation", "elapsed": {"wall": 0.25, "ggc_mem": 4}}]},
                {"name": "TOTAL", "elapsed": {"wall": 1.0, "ggc_mem": 20}}
            ]}},
            "passes": [{"name": "pre", "type": "gimple", "list": "rest", "parent": -1, "instance": 7, "gc_ns": 1, "count": 3, "inclusive_ns": 9, "self_ns": 8},
                       {"name": "ira", "type": "rtl", "list": "rest", "parent": 0, "instance": 9, "gc_ns": 0, "count": 1, "inclusive_ns": 4, "self_ns": 4}],
            "functions": {"files": ["/p/a.h", "/p/a.cc"], "list": [
                ["f<int>", "_Z1fIiEvv", 0, 3, 100, 1],
                ["main", "main", 1, 9, 50, 2],
                ["anon", null, -1, 0, 0, 0]
            ], "passes": [[[0, 60], [1, 40]], [[0, 50]], []],
               "bodies": [[0, 1, 9, 5], null, [3, 0, 7, 7]]},
            "includes": {"files": [{"path": "/p/a.h", "bytes": 42}, {"path": "<built-in>", "bytes": null},
                                   {"path": "/p/x/../a.h", "bytes": 42}],
                         "nodes": [[0, -1, 11], [1, 0, 2]],
                         "directives": [[-1, "include", "a.h", 0, 1, 0], [0, "include", "a.h", 0, 2, -1],
                                        [0, "include", "a.h", 0, 3, -1]],
                         "directive_files": [0, -1, 2]},
        }))
    }

    #[test]
    fn records_survive_packing() {
        let dir = tempfile::tempdir().unwrap();
        let original = vec![sample(), sample()];
        write(dir.path(), &original, &[PathBuf::from("inv/bad.json")]).unwrap();
        let (records, unreadable) = read(dir.path()).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(unreadable, [dir.path().join("inv/bad.json")]);
        let (a, b) = (&original[1], &records[1]);
        assert_eq!(b.process.argv, a.process.argv);
        assert_eq!(b.process.cwd, a.process.cwd);
        assert_eq!(b.time.wall_ns(), a.time.wall_ns());
        assert_eq!(b.phases(), a.phases());
        assert_eq!(b.timevars().unwrap(), a.timevars().unwrap());
        let fa: Vec<_> = a.functions.iter().map(|f| format!("{f:?}")).collect();
        let fb: Vec<_> = b.functions.iter().map(|f| format!("{f:?}")).collect();
        assert_eq!(fa, fb);
        assert_eq!(
            b.functions.iter().next().unwrap().pass_times,
            [(0, 60), (1, 40)]
        );
        let (ia, ib) = (a.includes.as_ref().unwrap(), b.includes.as_ref().unwrap());
        assert_eq!(ib.nodes.len(), ia.nodes.len());
        assert_eq!(ib.files[0].path, "/p/a.h");
        assert_eq!(ib.files[0].bytes, Some(42));
        assert_eq!(ib.directives, ia.directives);
        // Also files only directives name, with their sizes.
        let named = |i: &Includes| -> Vec<Option<(String, Option<u64>)>> {
            let file = |f: &i64| {
                let f = &i.files[usize::try_from(*f).ok()?];
                Some((f.path.clone(), f.bytes))
            };
            i.directive_files.iter().map(file).collect()
        };
        assert_eq!(named(ib), named(ia));
        assert_eq!(named(ib)[2], Some(("/p/x/../a.h".to_owned(), Some(42))));
        assert_eq!(format!("{:?}", b.passes), format!("{:?}", a.passes));
        assert_eq!(b.gc.events, a.gc.events);
        assert_eq!(b.own, a.own);
    }
}
