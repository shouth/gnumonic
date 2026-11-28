// SPDX-License-Identifier: Apache-2.0
//
// One unit, one function or template, one header.

import { useMemo } from "react";
import { rowsOf, timeOfFn, type FnEntry, type Model } from "../data/model";
import type { FunctionOrigins } from "../data/types";
import type { FlameNode } from "../data/flame";
import { TEMPLATE_KINDS } from "./Lists";
import { abbreviate, bytes, dur, estimate, functionParts, headerTime, partlyEstimated, pct, plural, size } from "../format";

const count = (n: number) => n.toLocaleString("en-US");
import { href } from "../route";
import { Table } from "../components/Table";
import { IncludeMap } from "../components/IncludeMap";
import { buildIncludeMap, mapAround, mapOfUnit } from "../data/includeMap";
import { Timeline } from "../components/Timeline";
import { Fact, FoldedSection, Name, NotFound, PageHead, Section, SelectionBar } from "../components/ui";
import { UnitBars } from "../components/UnitBars";
import { TimeTree } from "../components/TimeTree";
import { fileTree, functionTree, functionUnits, requestTree, unitTree } from "../data/flame";
import { Timevars } from "../components/Timevars";


export function UnitPage({ m, u }: { m: Model; u: number }) {
  // The tree's blocks are what is open and selected: keep them across renders.
  const tree = useMemo(() => (u < m.nUnits ? unitTree(m, u) : null), [m, u]);
  const graph = useMemo(() => {
    const map = buildIncludeMap(m);
    return map && mapOfUnit(m, map, u);
  }, [m, u]);
  if (!tree) return <NotFound />;
  const V = m.view;
  const U = V.units;
  const wall = m.wall(u);
  const compiles = m.unitsOf(U.source[u]).length;
  const self = new Map([[u, wall]]);
  return (
    <div className="page">
      <PageHead kind="unit" title={m.unitName(u)} mono sub={
        <>
          {compiles > 1 && <>One of {compiles} compiles of {m.str(U.source[u])} </>}
          {U.errors[u] && <span className="err">The compiler reported errors.</span>}
        </>
      } />
      <Section
        title="Wall"
        aside={<span className="head-value" title="From the start to the end of the compiler run">{dur(wall)}</span>}
      >
        <Timeline m={m} highlight={{ units: self, label: "wall" }} lane={8} />
      </Section>
      <Section title="Inside this unit">
        <TimeTree
          m={m}
          root={tree}
          unit={u}
          facts={
            <>
              <Fact value={pct(U.share_ns[u], V.build.wall_ns)} label="of the build" title="The build's wall time divided among the compilers running at each instant" />
              <Fact value={dur(U.cpu_ns[u])} label="CPU" title="User and system time of the compiler run" />
              <Fact value={bytes(U.peak_rss_bytes[u])} label="memory" title="Peak resident set size of the compiler run" />
            </>
          }
        />
      </Section>
      {graph && (
        <Section title="Includes">
          <IncludeMap key={"includes" + u} m={m} graph={graph} focus={U.source[u]} single />
        </Section>
      )}
      <Timevars m={m} unit={u} />
      <FoldedSection title="Compiler command">
        <pre className="cmd mono">{U.argv[u].map(m.str).join(" ")}</pre>
      </FoldedSection>
    </div>
  );
}

/** Whether functions are declared inline, in the line under a title. */
function Inline({ m, keys }: { m: Model; keys: number[] }) {
  if (keys.length === 0) return null;
  const n = keys.filter((k) => m.fnMap.get(k)!.inline).length;
  return (
    <span title="Declared inline, also by being defined in a class or constexpr">
      {" · "}
      {n === keys.length ? "inline" : n === 0 ? "not inline" : `${n} inline`}
    </span>
  );
}

function DefinedIn({ m, file, line }: { m: Model; file: number; line?: number }) {
  const path = m.str(file);
  if (!path) return <span className="muted">unknown</span>;
  const text = line !== undefined ? `${path}:${line}` : path;
  return m.headerMap.has(file) ? <a className="mono" href={href.header(file)}>{text}</a> : <span className="mono">{text}</span>;
}

export function FunctionPage({ m, k }: { m: Model; k: number }) {
  const f = m.fnMap.get(k);
  const tree = useMemo(() => (f ? functionTree(m, f) : null), [m, f]);
  const units = useMemo(() => (f ? functionUnits(m, f) : null), [m, f]);
  if (!f) return <NotFound />;
  const origins = m.originsOf(k);
  return (
    <div className="page">
      <PageHead kind="function" title={m.str(f.name)} mono sub={
        <>
          <DefinedIn m={m} file={f.file} line={f.line} />
          {m.templateMap.has(f.group) && <> · instance of <a className="mono" href={href.template(f.group)}>{abbreviate(m.str(f.group), 60)}</a></>}
          <Inline m={m} keys={[k]} />
        </>
      } />
      {tree && (
        <Section
          title="Front end and optimization"
          aside={<span className="head-value" title="The front end's time in its body, and the time of the optimization passes, summed over units; without what it requests">{dur(timeOfFn(f))}</span>}
        >
          <TimeTree
            m={m}
            root={tree}
            facts={
              <>
                {f.total > 0 && <Fact value={pct(f.total, m.view.build.compiler_wall_ns)} label="optimizing" title="The time optimizing it, of the wall time of all compiler runs" />}
                {f.main > 0 && <Fact value={dur(f.main)} label="all_passes" title="Optimizing it and generating its code, after GCC looked at the whole unit (GCC's list all_passes)" />}
              </>
            }
          />
        </Section>
      )}
      {f.code && f.code.insns > 0 && (
        <Section
          title="Its code"
          aside={<span className="head-value" title={`What GCC compiled it to, but debug instructions, summed over the ${plural(f.code.units, "unit")} that did; with what was inlined into it, which its optimization took the time of`}>{count(f.code.insns)} instructions</span>}
        >
          <ItsCode m={m} f={f} />
        </Section>
      )}
      {f.code && f.code.inlinedCopies > 0 && (
        <Section
          title="Inlined into"
          aside={<span className="head-value" title={`Copies of its body that inlining left in other functions, in ${plural(f.code.inlinedUnits, "unit")}, and their instructions: those functions' optimization took the time of them`}>{count(f.code.inlinedCopies)}× · {count(f.code.inlinedInsns)} instructions</span>}
        >
          <InlinedInto m={m} f={f} />
        </Section>
      )}
      {origins && origins.rows.place.length > 0 && (
        <Section title="Requested from" aside={<span className="head-value" title="Places in the units' sources where what needs it first starts">{plural(origins.rows.place.length, "place")}</span>}>
          <Origins m={m} of={origins} />
        </Section>
      )}
      {units && units.children.length > 0 && (
        <Section title="Units" aside={<span className="head-value" title="The same, summed over units">{dur(units.value)}</span>}>
          <UnitList m={m} root={units} title="Units with its body or that optimize it" />
        </Section>
      )}
    </div>
  );
}

interface OriginRow {
  key: number;
  place: string;
  header?: number;
  fn?: string;
  text?: string;
  units: number[];
}

/**
 * Where in each unit what needs a function first starts, as GCC's "required from here" tells: a line of the unit's
 * source or of a header it includes. Only the first is told: other places can need it too.
 */
function Origins({ m, of }: { m: Model; of: FunctionOrigins }) {
  const O = of.rows;
  const S = of.strings;
  const rows: OriginRow[] = O.place.map((p, i) => {
    const place = p >= 0 ? S[p] : "";
    return {
      key: i, place, header: p >= 0 ? m.headerOfPlace(place) : undefined,
      fn: O.function[i] >= 0 ? S[O.function[i]] : undefined,
      text: O.text[i] >= 0 ? S[O.text[i]].trim() : undefined,
      units: O.units[i],
    };
  });
  const names = (r: OriginRow) => r.units.map((u) => m.unitName(u));
  return (
    <Table<OriginRow>
      rows={rows}
      rowKey={(r) => r.key}
      href={(r) => (r.units.length === 1 ? href.unit(r.units[0]) : r.header !== undefined ? href.header(r.header) : undefined)}
      noun="places"
      sort="units"
      limit={12}
      search={(r) => `${r.place} ${r.fn ?? ""} ${r.text ?? ""} ${names(r).join(" ")}`}
      columns={[
        {
          id: "place", label: "Place", value: (r) => r.place,
          render: (r) =>
            r.place ? (
              <span className="mono" title={[r.place, r.fn, r.text].filter(Boolean).join("\n")}>
                {r.fn && <><Name parts={functionParts(r.fn)} />{" "}</>}
                <span className={r.fn ? "muted" : undefined}>{r.fn ? r.place.split("/").pop() : r.place}</span>
                {r.text && <span className="muted">{"  "}{r.text}</span>}
              </span>
            ) : (
              <span className="muted" title="GCC tells no file of where it starts">where, not known</span>
            ),
        },
        {
          id: "in", label: "In", width: "minmax(0, 0.6fr)", title: "The units in which it is so", value: (r) => names(r)[0] ?? "",
          render: (r) => <span className="muted" title={names(r).join("\n")}>{names(r).slice(0, 3).join(", ")}{r.units.length > 3 ? ", …" : ""}</span>,
        },
        { id: "units", label: "Units", num: true, bar: true, tone: "unit", title: "Units in which what needs it first starts here", value: (r) => r.units.length },
      ]}
    />
  );
}

/** A row of what a function's code is made of, or of where it is inlined. */
interface CodeRow {
  key: string;
  fn?: number;
  label?: string;
  insns: number;
  copies?: number;
  units?: number;
  title?: string;
}

function CodeTable({ m, rows, noun, of }: { m: Model; rows: CodeRow[]; noun: string; of: string }) {
  const name = (r: CodeRow) => (r.fn !== undefined ? m.str(m.fnMap.get(r.fn)?.name ?? -1) || "?" : r.label ?? "");
  return (
    <Table<CodeRow>
      rows={rows}
      rowKey={(r) => r.key}
      href={(r) => (r.fn !== undefined && m.fnMap.has(r.fn) ? href.fn(r.fn) : undefined)}
      noun={noun}
      sort="insns"
      limit={12}
      columns={[
        {
          id: "name", label: of, value: name,
          render: (r) => (r.fn !== undefined ? <span className="mono" title={name(r)}><Name parts={functionParts(name(r))} /></span> : <span className="muted" title={r.title}>{name(r)}</span>),
        },
        { id: "insns", label: "Instructions", num: true, bar: true, tone: "back", value: (r) => r.insns, render: (r) => count(r.insns) },
        { id: "copies", label: "Copies", num: true, title: "Copies inlining left", value: (r) => r.copies ?? 0, render: (r) => (r.copies ? count(r.copies) : "–") },
        { id: "units", label: "Units", num: true, title: "Units with them", value: (r) => r.units ?? 0, render: (r) => r.units || "–" },
      ]}
    />
  );
}

/** What a function was compiled to: its own code and that of the functions inlined into it. */
function ItsCode({ m, f }: { m: Model; f: FnEntry }) {
  const code = f.code!;
  const listed = m.inlinedInto(f.key);
  const rest = code.ofInlined - listed.reduce((a, i) => a + i.insns, 0);
  const rows: CodeRow[] = [
    { key: "own", label: "its own", insns: code.insns - code.ofInlined, units: code.units, title: "What is of no function inlined into it" },
    ...listed.map((i) => ({ key: String(i.from), fn: i.from, insns: i.insns, copies: i.copies, units: i.units })),
    ...(rest > 0 ? [{ key: "rest", label: "other functions inlined", insns: rest, title: "Each a small part of it" }] : []),
  ];
  return <CodeTable m={m} rows={rows} noun="parts" of="Of" />;
}

/** Where inlining left copies of a function. */
function InlinedInto({ m, f }: { m: Model; f: FnEntry }) {
  const code = f.code!;
  const listed = m.inlinedFrom(f.key);
  const rest = code.inlinedInsns - listed.reduce((a, i) => a + i.insns, 0);
  const rows: CodeRow[] = [
    ...listed.map((i) => ({ key: String(i.into), fn: i.into, insns: i.insns, copies: i.copies, units: i.units })),
    ...(rest > 0 ? [{ key: "rest", label: "elsewhere", insns: rest, title: "In copies of other functions inlined, or each a small part of a function" }] : []),
  ];
  return <CodeTable m={m} rows={rows} noun="functions" of="Into" />;
}

/** An instance of a template, with its own time: the front end's (estimated) and its optimization. */
interface InstanceRow {
  key: string;
  label: string;
  fn?: number;
  front: number;
  samples: number;
  back: number;
  units?: number;
}

export function TemplatePage({ m, name }: { m: Model; name: number }) {
  const t = m.templateMap.get(name);
  const details = t && m.templateDetails(t);
  const down = useMemo(() => details && requestTree(m, details, "down", m.str(name)), [m, details, name]);
  if (!t || !down) return <NotFound />;
  const g = m.groupMap.get(name);
  const back = g?.total ?? 0;
  // Estimated, of a part of the samples.
  const part = (ns: number) => estimate(ns, (t.samples * ns) / Math.max(t.front, 1));
  // Its instances, each without what it requests.
  // Of the tree's first level, also in its list row.
  const rows: InstanceRow[] = down.children
    .flatMap((n) => (n.kind === "list" ? n.children : [n]))
    .filter((n) => n.kind === "request" || n.kind === "fn")
    .map((n, i) => {
      const itself = n.children.length ? n.children.find((c) => c.label === "itself") : n;
      const fn = typeof n.ref === "number" && m.fnMap.has(n.ref) ? n.ref : undefined;
      return { key: String(i), label: n.name ?? n.label, fn, front: itself?.value ?? 0, samples: itself?.samples ?? 0, back: fn !== undefined ? m.fnMap.get(fn)!.total : 0, units: n.unitCount };
    });
  return (
    <div className="page">
      <PageHead kind={TEMPLATE_KINDS[t.kind]} title={m.str(name)} mono sub={
        <>
          <DefinedIn m={m} file={t.file} line={t.line || undefined} />
        </>
      } />
      <Section
        title="Its instances"
        aside={<span className="head-value" title="The front end's time processing its instances (estimated from samples) and optimizing them, summed over units; without the instances they request">{partlyEstimated(t.own + back, t.own, (t.samples * t.own) / Math.max(t.front, 1))}</span>}
      >
        <SelectionBar name="all instances">
          {t.units > 0 && <Fact value={`${t.units} of ${m.nUnits}`} label="units" title="Units that instantiate it or match it" />}
          {t.instances > 0 && <Fact value={t.instances} label={t.instances === 1 ? "instance" : "instances"} title="Distinct instances (with which arguments) that units instantiate" />}
          <Fact value={part(t.own)} label="front end" title="Processing its instances, without the instances they request; estimated from samples" />
          {back > 0 && <Fact value={dur(back)} label="optimization" title="Optimizing its instances that are functions; measured" />}
        </SelectionBar>
        <Table<InstanceRow>
          rows={rows}
          rowKey={(r) => r.key}
          href={(r) => (r.fn !== undefined ? href.fn(r.fn) : undefined)}
          noun="instances"
          sort="time"
          limit={20}
          columns={[
            { id: "name", label: "Instance", value: (r) => r.label, render: (r) => <span className="mono" title={r.label}><Name parts={functionParts(r.label)} /></span> },
            {
              id: "time", label: "Time", num: true, bar: true,
              title: "The front end's time processing it, without what it requests (blue, estimated from samples), and optimizing it (orange), summed over units",
              value: (r) => r.front + r.back,
              parts: (r) => [{ value: r.front, tone: "front", hatched: true }, { value: r.back, tone: "back" }],
              render: (r) => partlyEstimated(r.front + r.back, r.front, r.samples),
            },
            { id: "units", label: "Units", num: true, title: "Units that instantiate it", value: (r) => r.units ?? 0, render: (r) => r.units || "–" },
          ]}
        />
      </Section>
    </div>
  );
}

/** Units by their part of a page's time. */
function UnitList({ m, root, title }: { m: Model; root: FlameNode; title: string }) {
  const values = useMemo(() => new Map(root.children.filter((n) => n.kind === "unit").map((n) => [n.ref as number, n.value])), [root]);
  const n = values.size;
  return <UnitBars m={m} values={values} rows={root} label={root.label} total={root.value} partition facts={<Fact value={`${n} of ${m.nUnits}`} label="units" title={title} />} />;
}

export function HeaderPage({ m, file }: { m: Model; file: number }) {
  const h = m.headerMap.get(file);
  const I = m.view.includes;
  const includers = useMemo(() => {
    const c = new Map<number, Set<number>>();
    for (let u = 0; u < m.nUnits; u++) {
      const nodes = rowsOf(m.includeRows, u);
      for (const i of nodes) {
        if (I.file[i] !== file) continue;
        const p = I.parent[i];
        const from = p < 0 ? m.view.units.source[u] : I.file[nodes[p]];
        let s = c.get(from);
        if (!s) c.set(from, (s = new Set()));
        s.add(u);
      }
    }
    return [...c.entries()].map(([f, us]) => ({ f, n: us.size }));
  }, [m, file]);
  const functions = useMemo(() => fileTree(m, file), [m, file]);
  const by = useMemo(() => new Map([...(h?.byUnit ?? [])].map(([u, t]) => [u, t.own + t.back.own] as const).filter(([, ns]) => ns > 0)), [h]);
  const around = useMemo(() => {
    const map = buildIncludeMap(m);
    const around = map && mapAround(map, file);
    return around;
  }, [m, file]);
  if (!h) return <NotFound />;
  return (
    <div className="page">
      <PageHead kind="header" title={m.str(file)} mono />
      <Section
        title="Front end and optimization"
        aside={<span className="head-value" title="The front end's time for the file, without the files it includes (reading it, its functions' bodies and what it declares), and optimizing the functions defined in it; summed over units; not the instances of templates its lines request, which are where they are requested first">{headerTime(h, "own", true)}</span>}
      >
        <UnitBars
          m={m}
          values={by}
          label="all units"
          total={h.own + h.back.own}
          partition
          facts={
            <>
              <Fact value={`${h.byUnit.size} of ${m.nUnits}`} label="units" title="Units whose includes lead to it" />
              <Fact value={dur(h.read.own)} label="reading" title="Of it, preprocessing (and lexing) the file" />
              {h.back.own > 0 && <Fact value={dur(h.back.own)} label="optimization" title="Of it, optimizing the functions defined in it, but templates' instances; a function inlined into another is optimized as part of that one" />}
              <Fact value={h.count} label="files" title="Files its includes lead to, in any unit" />
              <Fact value={h.bytes !== null ? size(h.bytes) : "unknown"} label="size" title="Size of the file" />
            </>
          }
        />
      </Section>
      {around ? (
        <Section title="Includes around it">
          <IncludeMap key={file} m={m} graph={around} focus={file} />
        </Section>
      ) : (
      <Section title="Included from">
        <Table<{ f: number; n: number }>
          rows={includers}
          rowKey={(e) => e.f}
          href={(e) => (m.headerMap.has(e.f) ? href.header(e.f) : undefined)}
          noun="files"
          sort="n"
          limit={10}
          columns={[
            { id: "f", label: "File", value: (e) => m.str(e.f), render: (e) => <span className="mono">{m.str(e.f)}</span> },
            { id: "n", label: "Units", num: true, width: "80px", title: "Units in which this file includes it", value: (e) => e.n },
          ]}
        />
      </Section>
      )}
      {functions && (
        <Section
          title="Its code"
          aside={<span className="head-value" title="The front end's time for this file but reading it (what it declares, its functions' bodies, what their lines request), and that of the optimization passes run on the same functions (those defined here, and the instances its lines request first), summed over units">{dur(functions.value)}</span>}
        >
          <TimeTree
            m={m}
            root={functions}
            facts={<Fact value={pct(functions.value, m.view.build.compiler_wall_ns)} label="of compile" title="Of the wall time of all compiler runs" />}
          />
        </Section>
      )}
    </div>
  );
}
