// SPDX-License-Identifier: Apache-2.0
//
// One unit, one function or template, one header.

import { Fragment, useMemo, useState } from "react";
import { rowsOf, timeOfFn, type FnEntry, type Model } from "../data/model";
import type { FunctionOrigins, TemplateDetails } from "../data/types";
import type { FlameNode } from "../data/flame";
import { TEMPLATE_KINDS } from "./Lists";
import { abbreviate, bytes, dur, estimate, functionParts, headerTime, partlyEstimated, pathParts, pct, plural, size } from "../format";

const count = (n: number) => n.toLocaleString("en-US");
import { href, query, setQuery } from "../route";
import { Table } from "../components/Table";
import { IncludeMap } from "../components/IncludeMap";
import { buildIncludeMap, mapAround, mapFiles, mapOfUnit } from "../data/includeMap";
import { modelRuns, Timeline } from "../components/Timeline";
import { Fact, FoldedSection, Icon, CppName, Name, NotFound, PageHead, Section, SelectionBar } from "../components/ui";
import { UnitBars } from "../components/UnitBars";
import { TimeTree } from "../components/TimeTree";
import { fileTree, functionRequestsTree, templateRequestsTree, functionTree, functionTreeByUnit, functionUnits, requestTree, unitTree } from "../data/flame";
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
      <PageHead kind="unit" title={m.unitName(u)} mono views={<FileViews m={m} file={U.source[u]} unit={u} shown="times" />} sub={
        <>
          {compiles > 1 && <>One of {compiles} compiles of {m.str(U.source[u])} </>}
          {U.errors[u] && <span className="err">The compiler reported errors.</span>}
        </>
      } />
      <Section
        title="Wall"
        aside={<span className="head-value" title="From the start to the end of the compiler run">{dur(wall)}</span>}
      >
        <Timeline runs={modelRuns(m)} wall={m.view.build.wall_ns} highlight={{ units: self, label: "wall" }} lane={8} />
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
          <IncludeMap key={"includes" + u} m={mapFiles(m)} graph={graph} focus={U.source[u]} single />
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

/** The page of a file of the project's source, at a line; undefined for other files, which have none. */
export function sourceLink(m: Model, file: number, unit: number | null = null, line?: number): string | undefined {
  const row = m.sourceRow(file);
  return row !== undefined ? href.source(row, unit, line) : undefined;
}

/**
 * The page of a file's times: of the unit given when the file is its source, else as a header, else of the unit it
 * is the source of (the list of them, when several are).
 */
export function timesLink(m: Model, file: number, unit: number | null = null): string | undefined {
  if (unit !== null && m.view.units.source[unit] === file) return href.unit(unit);
  if (m.headerMap.has(file)) return href.header(file);
  const units = m.unitsOf(file);
  if (units.length === 1) return href.unit(units[0]);
  return units.length > 1 ? `${href.units}?q=${encodeURIComponent(m.str(file))}` : undefined;
}

/** The two pages of a file of the project, its times and its source, one of which is shown; none for other files. */
export function FileViews({ m, file, unit = null, shown }: { m: Model; file: number; unit?: number | null; shown: "times" | "source" }) {
  const row = m.sourceRow(file);
  const times = timesLink(m, file, unit);
  if (row === undefined || times === undefined) return null;
  const reads = unit !== null && m.unitsReading(file).includes(unit);
  const views = [
    { id: "times", label: "Times", to: times, title: "What compiling it took" },
    { id: "source", label: "Source", to: href.source(row, reads ? unit : null), title: "What is in it, as the build read it, with what its lines took" },
  ];
  return (
    <nav className="modes page-views" aria-label="Show the file's">
      {views.map((v) => (
        <a key={v.id} href={v.to} className={v.id === shown ? "active" : undefined} title={v.title}>{v.label}</a>
      ))}
    </nav>
  );
}

function DefinedIn({ m, file, line }: { m: Model; file: number; line?: number }) {
  const path = m.str(file);
  if (!path) return <span className="muted">unknown</span>;
  const text = line !== undefined ? `${path}:${line}` : path;
  // With a line, its source there; a file alone, the page of its times.
  const to = line !== undefined ? sourceLink(m, file, null, line) : timesLink(m, file);
  return to ? <a className="mono name-link" href={to}><Name parts={pathParts(text)} /></a> : <span className="mono">{text}</span>;
}

export function FunctionPage({ m, k }: { m: Model; k: number }) {
  const f = m.fnMap.get(k);
  const [byUnit, setByUnitState] = useState(() => query().get("tree") === "units");
  const setByUnit = (b: boolean) => {
    setByUnitState(b);
    setQuery({ tree: b ? "units" : null });
  };
  const tree = useMemo(() => (f ? (byUnit ? functionTreeByUnit : functionTree)(m, f) : null), [m, f, byUnit]);
  const units = useMemo(() => (f ? functionUnits(m, f) : null), [m, f]);
  const requests = m.requestsOf(k);
  const requested = useMemo(() => (f && requests ? functionRequestsTree(m, f, requests.all.tree, requests.all.back) : null), [m, f, requests]);
  if (!f) return <NotFound />;
  const origins = m.originsOf(k);
  return (
    <div className="page">
      <PageHead kind="function" title={<CppName parts={functionParts(m.str(f.name))} />} mono sub={
        <>
          <DefinedIn m={m} file={f.file} line={f.line} />
          {m.templateMap.has(f.group) && <> · instance of <a className="mono" href={href.template(f.group)}>{abbreviate(m.str(f.group), 60)}</a></>}
          <Inline m={m} keys={[k]} />
        </>
      } />
      {tree && (
        <Section
          title="Front end and optimization"
          aside={
            <>
              <span className="head-value" title="The front end's time in its body, and the time of the optimization passes, summed over units; without what it requests">{dur(timeOfFn(f))}</span>
              <nav className="modes" aria-label="Show the time by">
                <button className={byUnit ? undefined : "active"} onClick={() => setByUnit(false)} title="Passes summed over the units">Passes</button>
                <button className={byUnit ? "active" : undefined} onClick={() => setByUnit(true)} title="Each unit, with its passes">By unit</button>
              </nav>
            </>
          }
        >
          <TimeTree
            m={m}
            root={tree}
            facts={
              <>
                {units && <PerUnit m={m} units={units} />}
                {f.total > 0 && <Fact value={pct(f.total, m.view.build.compiler_wall_ns)} label="optimizing" title="The time optimizing it, of the wall time of all compiler runs" />}
                {f.main > 0 && <Fact value={dur(f.main)} label="all_passes" title="Optimizing it and generating its code, after GCC looked at the whole unit (GCC's list all_passes)" />}
              </>
            }
          />
        </Section>
      )}
      {requested && requested.value > 0 && (
        <Section
          title="What it requests"
          aside={<span className="head-value" title="The instances of templates it requests first, and all they request in turn: the front end's time for them (in part estimated from samples) and optimizing those that are functions, summed over units; not its own time">{dur(requested.value)}</span>}
        >
          <TimeTree
            m={m}
            root={requested}
            initiallyOpen={(n) => n === requested}
            facts={
              <>
                <Fact value={dur(requested.parts![0].value)} label="front end" title="Of it, the front end's time: instantiating, in part estimated from samples" />
                <Fact value={dur(requested.parts![1].value)} label="optimization" title="Of it, optimizing the instances that are functions" />
                <Fact value={pct(requested.value, m.view.build.compiler_wall_ns)} label="of compile" title="Of the wall time of all compiler runs" />
              </>
            }
          />
        </Section>
      )}
      {origins && origins.rows.place.length > 0 && (
        <Section title="Requested from" aside={<span className="head-value" title="Places in the units' sources where what needs it first starts">{plural(origins.rows.place.length, "place")}</span>}>
          <Origins m={m} of={origins} />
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
    </div>
  );
}

interface OriginRow {
  key: number;
  place: string;
  fn?: string;
  text?: string;
  units: number[];
}

/**
 * Where in each unit what needs a function first starts, as GCC's "required from here" tells: a line of the unit's
 * source or of a header it includes. Only the first is told: other places can need it too.
 */
function Origins({ m, of }: { m: Model; of: FunctionOrigins }) {
  // What each unit takes for it: its body and optimizing it.
  const ns = new Map(of.rows.units.flatMap((us, i) => us.map((u, j) => [u, of.rows.ns[i][j]] as const)));
  const of_ = (u: number) => ns.get(u) ?? 0;
  const O = of.rows;
  const S = m.view.strings;
  const rows: OriginRow[] = O.place.map((p, i) => {
    const place = p >= 0 ? S[p] : "";
    return {
      key: i, place,
      fn: O.function[i] >= 0 ? S[O.function[i]] : undefined,
      text: O.text[i] >= 0 ? S[O.text[i]].trim() : undefined,
      units: O.units[i],
    };
  });
  for (const r of rows) r.units.sort((a, b) => of_(b) - of_(a));
  const total = (r: OriginRow) => r.units.reduce((a, u) => a + of_(u), 0);
  rows.sort((a, b) => total(b) - total(a) || b.units.length - a.units.length);
  const [open, setOpen] = useState<Set<number>>(() => new Set(rows.length === 1 ? [0] : []));
  const [all, setAll] = useState(false);
  // Places and their units on the same scale.
  const most = Math.max(1, ...rows.map(total));
  const shown = all ? rows : rows.slice(0, 12);
  const toggle = (k: number) => setOpen((o) => new Set(o.has(k) ? [...o].filter((x) => x !== k) : [...o, k]));
  return (
    <>
      <div className="bar-tree origins">
        {shown.map((r) => {
          const isOpen = open.has(r.key);
          return (
            <Fragment key={r.key}>
              <div className="bt-row" onClick={() => toggle(r.key)} title={[r.place, r.text].filter(Boolean).join("\n")}>
                <span className="bt-name">
                  <button className="twisty" aria-label={isOpen ? "Collapse" : "Expand"}>
                    <Icon name="chevron" className={isOpen ? "open" : ""} />
                  </button>
                  <PlaceLabel m={m} r={r} />
                </span>
                <span className="bt-bars" title="What the units it is the place of take for it (its body and optimizing it), summed">
                  <span className="bt-bar tone-unit" style={{ width: `calc((100% - 150px) * ${total(r) / most})` }} />
                  <span className="bt-value">{dur(total(r))}<span className="muted">in {plural(r.units.length, "unit")}</span></span>
                </span>
              </div>
              {isOpen &&
                r.units.map((u) => (
                  <div key={`${r.key}-${u}`} className="bt-row">
                    <span className="bt-name" style={{ paddingLeft: 34 }}>
                      {placeIn(m, r.place, u) ? (
                        <a className="bt-label mono name-link" href={placeIn(m, r.place, u)} title={`${r.place}, as ${m.unitName(u)} read it`}><Name parts={pathParts(m.unitName(u))} /></a>
                      ) : (
                        <span className="bt-label mono"><Name parts={pathParts(m.unitName(u))} /></span>
                      )}
                    </span>
                    <span className="bt-bars" title="What this unit takes for it: its body and optimizing it">
                      <span className="bt-bar tone-unit" style={{ width: `calc((100% - 150px) * ${of_(u) / most})` }} />
                      <span className="bt-value">{dur(of_(u))}</span>
                    </span>
                  </div>
                ))}
            </Fragment>
          );
        })}
      </div>
      {!all && rows.length > shown.length && (
        <button className="more" onClick={() => setAll(true)}>
          Show all {plural(rows.length, "place")}
        </button>
      )}
    </>
  );
}

/** A place as a unit has it: the line in its source as the unit read it; none outside of the project. */
function placeIn(m: Model, place: string, unit: number): string | undefined {
  const at = place ? m.sourceAt(place) : undefined;
  return at && href.source(at.row, unit, at.line);
}

/** A place in the source: the function around it, its file and line, and what is written there. */
function PlaceLabel({ m, r }: { m: Model; r: { place: string; fn?: string; text?: string } }) {
  const source = r.place ? m.sourceAt(r.place) : undefined;
  const link = source && href.source(source.row, null, source.line);
  return (
    <>
      {r.place ? (
        <span className="bt-label mono">
          {r.fn && <><CppName parts={functionParts(r.fn)} />{" "}</>}
          {link !== undefined ? (
            <a className="name-link" href={link} onClick={(e) => e.stopPropagation()}><Name parts={pathParts(r.fn ? r.place.split("/").pop()! : r.place)} /></a>
          ) : (
            <span className={r.fn ? "muted" : undefined}>{r.fn ? r.place.split("/").pop() : r.place}</span>
          )}
        </span>
      ) : (
        <span className="bt-label muted" title="GCC tells no file of where it starts">where, not known</span>
      )}
      {r.text && <span className="bt-gloss mono code">{r.text}</span>}
    </>
  );
}

interface TemplateOriginRow {
  key: number;
  place: string;
  fn?: string;
  text?: string;
  ns: number;
  units: number;
  /** Function key, its time, and its units with the time in each. */
  functions: [number, number, [number, number][]][];
}

/**
 * Where a template's instances that are functions are requested from first, by place, as GCC's "required from here"
 * tells: what those take in the units it is the place of; each place folds open to the instances it requests.
 */
function TemplateOrigins({ m, d }: { m: Model; d: TemplateDetails }) {
  const O = d.origins;
  const S = m.view.strings;
  const rows: TemplateOriginRow[] = O.place.map((p, i) => {
    const place = p >= 0 ? S[p] : "";
    return {
      key: i, place,
      fn: O.function[i] >= 0 ? S[O.function[i]] : undefined,
      text: O.text[i] >= 0 ? S[O.text[i]].trim() : undefined,
      ns: O.ns[i], units: O.units[i],
      functions: O.functions[i].map((k, j) => [k, O.function_ns[i][j], O.function_units[i][j].map((u, n) => [u, O.function_unit_ns[i][j][n]] as [number, number])]),
    };
  });
  const [open, setOpen] = useState<Set<string>>(() => new Set(rows.length === 1 ? ["0"] : []));
  const [all, setAll] = useState(false);
  const most = Math.max(1, ...rows.map((r) => r.ns));
  const shown = all ? rows : rows.slice(0, 12);
  const toggle = (k: string) => setOpen((o) => new Set(o.has(k) ? [...o].filter((x) => x !== k) : [...o, k]));
  const nameOf = (k: number) => m.str(m.fnMap.get(k)?.name ?? -1) || "?";
  return (
    <>
      <div className="bar-tree origins">
        {shown.map((r) => {
          const isOpen = open.has(String(r.key));
          return (
            <Fragment key={r.key}>
              <div className="bt-row" onClick={() => toggle(String(r.key))} title={[r.place, r.text].filter(Boolean).join("\n")}>
                <span className="bt-name">
                  <button className="twisty" aria-label={isOpen ? "Collapse" : "Expand"}>
                    <Icon name="chevron" className={isOpen ? "open" : ""} />
                  </button>
                  <PlaceLabel m={m} r={r} />
                </span>
                <span className="bt-bars" title="What its instances requested from here take in the units it is the place of (their bodies and optimizing them), summed">
                  <span className="bt-bar tone-unit" style={{ width: `calc((100% - 150px) * ${r.ns / most})` }} />
                  <span className="bt-value">{dur(r.ns)}<span className="muted">in {plural(r.units, "unit")}</span></span>
                </span>
              </div>
              {isOpen &&
                r.functions.map(([k, ns, units]) => {
                  const id = `${r.key}-${k}`;
                  const fnOpen = open.has(id);
                  return (
                    <Fragment key={id}>
                      <div className="bt-row" onClick={() => toggle(id)}>
                        <span className="bt-name" style={{ paddingLeft: 16 }}>
                          <button className="twisty" aria-label={fnOpen ? "Collapse" : "Expand"}>
                            <Icon name="chevron" className={fnOpen ? "open" : ""} />
                          </button>
                          {m.fnMap.has(k) ? (
                            <a className="bt-label mono name-link" href={href.fn(k)} onClick={(e) => e.stopPropagation()}><CppName parts={functionParts(nameOf(k))} /></a>
                          ) : (
                            <span className="bt-label mono">{nameOf(k)}</span>
                          )}
                        </span>
                        <span className="bt-bars" title="What this instance takes in the units it is requested from here in">
                          <span className="bt-bar tone-unit" style={{ width: `calc((100% - 150px) * ${ns / most})` }} />
                          <span className="bt-value">{dur(ns)}<span className="muted">in {plural(units.length, "unit")}</span></span>
                        </span>
                      </div>
                      {fnOpen &&
                        units.map(([u, uns]) => (
                          <div key={`${id}-${u}`} className="bt-row">
                            <span className="bt-name" style={{ paddingLeft: 52 }}>
                              {placeIn(m, r.place, u) ? (
                        <a className="bt-label mono name-link" href={placeIn(m, r.place, u)} title={`${r.place}, as ${m.unitName(u)} read it`}><Name parts={pathParts(m.unitName(u))} /></a>
                      ) : (
                        <span className="bt-label mono"><Name parts={pathParts(m.unitName(u))} /></span>
                      )}
                            </span>
                            <span className="bt-bars" title="What this unit takes for it: its body and optimizing it">
                              <span className="bt-bar tone-unit" style={{ width: `calc((100% - 150px) * ${uns / most})` }} />
                              <span className="bt-value">{dur(uns)}</span>
                            </span>
                          </div>
                        ))}
                    </Fragment>
                  );
                })}
            </Fragment>
          );
        })}
      </div>
      {!all && rows.length > shown.length && (
        <button className="more" onClick={() => setAll(true)}>
          Show all {plural(rows.length, "place")}
        </button>
      )}
      {O.others > 0 && <p className="note">And {plural(O.others, "other place")}, {dur(O.others_ns)} in all.</p>}
    </>
  );
}

interface InlinedRow {
  group: number;
  insns: number;
  copies: number;
  fns: number;
}

/** What was inlined into a template's instances, by the template or function it is of: what their size is made of. */
function InlinedIntoTemplate({ m, fns, own, ofInlined }: { m: Model; fns: FnEntry[]; own: number; ofInlined: number }) {
  const rows = useMemo(() => {
    const by = new Map<number, InlinedRow & { keys: Set<number> }>();
    for (const f of fns) {
      for (const i of m.inlinedInto(f.key)) {
        const g = m.fnMap.get(i.from)?.group;
        if (g === undefined) continue;
        const r = by.get(g) ?? { group: g, insns: 0, copies: 0, fns: 0, keys: new Set<number>() };
        r.insns += i.insns;
        r.copies += i.copies;
        r.keys.add(i.from);
        r.fns = r.keys.size;
        by.set(g, r);
      }
    }
    return [...by.values()];
  }, [m, fns]);
  const listed = rows.reduce((a, r) => a + r.insns, 0);
  // Their own, then what is inlined by what it is of, then the rest.
  const all: InlinedRow[] = [{ group: -2, insns: own, copies: 0, fns: 0 }, ...rows, ...(ofInlined > listed ? [{ group: -1, insns: ofInlined - listed, copies: 0, fns: 0 }] : [])];
  const n = (x: number) => x.toLocaleString("en-US");
  const link = (r: InlinedRow) => {
    if (r.group < 0) return undefined;
    if (m.templateMap.has(r.group)) return href.template(r.group);
    const keys = m.groupMap.get(r.group)?.keys ?? [];
    return keys.length === 1 ? href.fn(keys[0]) : undefined;
  };
  return (
    <div>
      <Table<InlinedRow>
        rows={all}
        rowKey={(r) => r.group}
        href={link}
        noun="parts"
        sort="insns"
        limit={8}
        columns={[
          {
            id: "name", label: "Part", value: (r) => (r.group < 0 ? "" : m.str(r.group)),
            render: (r) =>
              r.group === -2 ? (
                <span className="muted" title="What is of no function inlined into them">their own</span>
              ) : r.group < 0 ? (
                <span className="muted" title="Each a small part of them, or more than this report keeps">other functions inlined</span>
              ) : (
                <span className="mono"><CppName parts={functionParts(m.str(r.group))} /></span>
              ),
          },
          { id: "insns", label: "Instructions", num: true, bar: true, tone: "back", value: (r) => r.insns, render: (r) => n(r.insns) },
          { id: "copies", label: "Copies", num: true, width: "80px", title: "Copies inlining left in its instances", value: (r) => r.copies, render: (r) => (r.copies ? n(r.copies) : "–") },
          { id: "fns", label: "Functions", num: true, width: "90px", title: "Its functions (instances) inlined", value: (r) => r.fns, render: (r) => r.fns || "–" },
        ]}
      />
    </div>
  );
}

/** How many units compile a function, and what one takes: the median, and the least and most when they differ much. */
function PerUnit({ m, units }: { m: Model; units: FlameNode }) {
  const each = units.children.filter((n) => n.kind === "unit").map((n) => n.value).sort((a, b) => a - b);
  if (each.length === 0) return null;
  const median = each[Math.floor(each.length / 2)];
  const [least, most] = [each[0], each[each.length - 1]];
  const spread = most > 2 * least;
  return (
    <>
      <Fact value={`${each.length} of ${m.nUnits}`} label="units" title="Units with its body or that optimize it: each does it again" />
      <Fact
        value={dur(median)}
        label="per unit"
        title={`What one unit takes for it (its body and optimizing it), the median of the units${spread ? "" : `; from ${dur(least)} to ${dur(most)}`}`}
      />
      {spread && <Fact value={`${dur(least)} – ${dur(most)}`} label="by unit" title="The least and the most one unit takes for it. Units differ: some only parse its body and do not optimize it (it is unused there, or left to another unit); or their flags, or what they inline, differ" />}
    </>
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
          render: (r) => (r.fn !== undefined ? <span className="mono"><CppName parts={functionParts(name(r))} /></span> : <span className="muted" title={r.title}>{name(r)}</span>),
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
  return <CodeTable m={m} rows={rows} noun="parts" of="Part" />;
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
  const requests = m.templateRequestsOf(name);
  const requested = useMemo(() => (requests ? templateRequestsTree(m, name, requests.front, requests.back) : null), [m, name, requests]);
  if (!t || !details || !down) return <NotFound />;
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
      <PageHead kind={TEMPLATE_KINDS[t.kind]} title={<CppName parts={functionParts(m.str(name))} />} mono sub={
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
            { id: "name", label: "Instance", value: (r) => r.label, render: (r) => <span className="mono"><CppName parts={functionParts(r.label)} /></span> },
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
      {details.origins.place.length > 0 && (
        <Section title="Requested from" aside={<span className="head-value" title="Places in the units' sources where what needs its instances that are functions first starts">{plural(details.origins.place.length + details.origins.others, "place")}</span>}>
          <TemplateOrigins m={m} d={details} />
        </Section>
      )}
      {requested && requested.value > 0 && (
        <Section
          title="What its instances request"
          aside={<span className="head-value" title="The instances of other templates its instances request first, and all they request in turn (an instance of it in another of it is that one's): the front end's time for them (in part estimated from samples) and optimizing those that are functions, summed over units; not its own time">{dur(requested.value)}</span>}
        >
          <TimeTree
            m={m}
            root={requested}
            initiallyOpen={(n) => n === requested}
            facts={
              <>
                <Fact value={dur(requested.parts![0].value)} label="front end" title="Of it, the front end's time: instantiating, in part estimated from samples" />
                <Fact value={dur(requested.parts![1].value)} label="optimization" title="Of it, optimizing the instances that are functions" />
                <Fact value={pct(requested.value, m.view.build.compiler_wall_ns)} label="of compile" title="Of the wall time of all compiler runs" />
              </>
            }
          />
        </Section>
      )}
      <TemplateCode m={m} name={name} />
    </div>
  );
}

/** What a template's instances that are functions were compiled to, and what inlining copied of them into others. */
function TemplateCode({ m, name }: { m: Model; name: number }) {
  const [byInstance, setByInstanceState] = useState(() => query().get("code") === "instances");
  const setByInstance = (b: boolean) => {
    setByInstanceState(b);
    setQuery({ code: b ? "instances" : null });
  };
  const fns = useMemo(() => (m.groupMap.get(name)?.keys ?? []).map((k) => m.fnMap.get(k)).filter((f): f is FnEntry => !!f?.code), [m, name]);
  if (fns.length === 0) return null;
  const sum = (of: (c: NonNullable<FnEntry["code"]>) => number) => fns.reduce((a, f) => a + of(f.code!), 0);
  const [insns, ofInlined, copies, inlined] = [sum((c) => c.insns), sum((c) => c.ofInlined), sum((c) => c.inlinedCopies), sum((c) => c.inlinedInsns)];
  if (insns + inlined === 0) return null;
  const n = (x: number) => x.toLocaleString("en-US");
  return (
    <Section
      title="Its code"
      aside={
        <>
          <span className="head-value" title="What GCC compiled its instances to, but debug instructions, summed over the units that did; with what was inlined into them, which their optimization took the time of">{count(insns)} instructions</span>
          <nav className="modes" aria-label="Show the code by">
            <button className={byInstance ? undefined : "active"} onClick={() => setByInstance(false)} title="What their code is made of: their own, and what was inlined into them">Made of</button>
            <button className={byInstance ? "active" : undefined} onClick={() => setByInstance(true)} title="Each instance's code">By instance</button>
          </nav>
        </>
      }
    >
      <SelectionBar name="all instances">
        <Fact value={fns.length} label={fns.length === 1 ? "instance" : "instances"} title="Its instances that are functions some unit compiled" />
        <Fact value={n(insns - ofInlined)} label="of their own" title="Their instructions that are of no function inlined into them" />
        <Fact value={n(ofInlined)} label="inlined into them" title="Their instructions that are of functions inlined into them" />
        {copies > 0 && <Fact value={`${n(copies)}× · ${n(inlined)}`} label="inlined elsewhere" title="Copies of their bodies that inlining left in other functions, and their instructions: those functions' optimization took the time of them" />}
      </SelectionBar>
      {!byInstance && <InlinedIntoTemplate m={m} fns={fns} own={insns - ofInlined} ofInlined={ofInlined} />}
      {byInstance && <Table<FnEntry>
        rows={fns}
        rowKey={(f) => f.key}
        href={(f) => href.fn(f.key)}
        noun="instances"
        sort="code"
        limit={12}
        columns={[
          { id: "name", label: "Instance", value: (f) => m.str(f.name), render: (f) => <span className="mono"><CppName parts={functionParts(m.str(f.name))} /></span> },
          {
            id: "code", label: "Instructions", num: true, bar: true,
            title: "What GCC compiled it to, summed over units: its own (solid), and the copies inlining left of it in other functions (hatched), which are in those functions' instructions as well",
            value: (f) => f.code!.insns + f.code!.inlinedInsns,
            parts: (f) => [{ value: f.code!.insns, tone: "back" }, { value: f.code!.inlinedInsns, tone: "back", hatched: true }],
            render: (f) => n(f.code!.insns + f.code!.inlinedInsns),
          },
          { id: "own", label: "Its own", num: true, width: "100px", title: "The instructions it was compiled to, summed over the units that compiled it", value: (f) => f.code!.insns, render: (f) => (f.code!.insns ? n(f.code!.insns) : "–") },
          { id: "units", label: "Units", num: true, width: "70px", title: "Units that compiled it", value: (f) => f.code!.units, render: (f) => f.code!.units || "–" },
          { id: "copies", label: "Copies", num: true, width: "80px", title: "Copies of it that inlining left in other functions", value: (f) => f.code!.inlinedCopies, render: (f) => (f.code!.inlinedCopies ? n(f.code!.inlinedCopies) : "–") },
        ]}
      />}
    </Section>
  );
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
      <PageHead kind="header" title={m.str(file)} mono views={<FileViews m={m} file={file} shown="times" />} />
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
          <IncludeMap key={file} m={mapFiles(m)} graph={around} focus={file} />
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
