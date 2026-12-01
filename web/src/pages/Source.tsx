// SPDX-License-Identifier: Apache-2.0
//
// A file of the project as the build read it, with what its lines took: what
// each requests (instances of templates), the bodies of the functions in it,
// and what its #include directives read; over all units or in one.

import { useEffect, useMemo, useState } from "react";
import { rowsOf, type Model } from "../data/model";
import type { SourcePart, Sid, UnitFrontEnd } from "../data/types";
import { dur, functionParts, headerTime, partlyEstimated, plural } from "../format";
import { href, query, setQuery } from "../route";
import { CppName, Fact, Icon, NotFound, PageHead, Section, SelectionBar } from "../components/ui";
import { FileViews, timesLink } from "./Details";
import { IncludedFrom, sourceOfFile, useChainPage, type Includer } from "./SourceNav";
import { LineList, type ListedLine } from "../components/LineList";
import { SourceView, type BodyRange, type LineNote, type MarkKind } from "../components/SourceView";

/**
 * An instance a line requests first, and its own time: of a function, the front end in its body and optimizing it,
 * as its page has them; of another (a class), the front end's time for it but what it requests.
 */
interface Requested {
  name: string;
  key: number;
  front: number;
  estimated: number;
  samples: number;
  back: number;
  /** Its body's time is measured (a function), not the tree's. */
  measured: boolean;
}

/**
 * What a line requests first, over the functions it is in: the front end's time for it, with the part estimated and
 * how many samples tell it, and optimizing the functions among it, in the units where this line requests them first.
 */
interface LineRequests {
  front: number;
  estimated: number;
  samples: number;
  back: number;
  /** By key (a function's number) or name. */
  instances: Map<string, Requested>;
  /** Those left out of the report, and their time. */
  others: number;
  othersNs: number;
}

const noRequests = (): LineRequests => ({ front: 0, estimated: 0, samples: 0, back: 0, instances: new Map(), others: 0, othersNs: 0 });
const requestTotal = (r: LineRequests) => r.front + r.back;
const requestTime = (r: LineRequests) => partlyEstimated(r.front + r.back, r.estimated, r.samples);

/** A function whose body starts at a line: its front end in it, and its optimization. */
interface Body {
  start: number;
  end: number;
  names: string[];
  key: number;
  front: number;
  back: number;
  /** Whether the front end's tree has it, which tells the front end's time in it. */
  inTree: boolean;
}

/** An #include directive: the file it names, and the units that read it there and that read nothing there. */
interface Include {
  file: Sid;
  read: number[];
  skipped: number[];
}

/** What the front end's tree tells of a file: what its lines request, its functions' bodies, what it declares. */
function fromTree(m: Model, f: UnitFrontEnd | null, file: Sid) {
  const lines = new Map<number, LineRequests>();
  const bodies = new Map<number, Body>();
  let declarations = 0;
  if (!f) return { lines, bodies, declarations };
  const T = f.tree;
  const children: number[][] = T.parent.map(() => []);
  T.parent.forEach((p, i) => p >= 0 && children[p].push(i));
  // The front end's time in the bodies below a row (of functions with no lines of their own too), but in what lines request.
  const bodyNs = (i: number): number => children[i].reduce((a, c) => a + (T.what[c] === 13 ? T.ns[c] : T.what[c] === 9 ? bodyNs(c) : 0), 0);
  const walk = (i: number) => {
    const what = T.what[i];
    if (what === 11 && T.name[i] >= 0) {
      const start = T.line[i];
      const b = bodies.get(start) ?? { start, end: start, names: [], key: -1, front: 0, back: 0, inTree: true };
      b.names.push(m.str(T.name[i]));
      if (T.key[i] >= 0) b.key = T.key[i];
      b.front += bodyNs(i);
      bodies.set(start, b);
    } else if (what === 6) {
      const line = T.line[i];
      const r = lines.get(line) ?? noRequests();
      // Functions in it (lambdas) are told of at their own lines.
      const within = children[i].filter((c) => T.what[c] === 11);
      r.front += T.ns[i] - within.reduce((a, c) => a + T.ns[c], 0);
      r.estimated += T.estimated_ns[i];
      r.samples += T.samples[i];
      // Each instance, also those requested for others it requests: its own, without theirs.
      const instances = (row: number) => {
        for (const c of children[row]) {
          if (T.what[c] === 2) {
            r.others += T.name[c];
            r.othersNs += T.ns[c];
          }
          if (T.what[c] !== 0) continue;
          const below = children[c].filter((d) => T.what[d] === 0 || T.what[d] === 2);
          const id = T.key[c] >= 0 ? `k${T.key[c]}` : `n${m.str(T.name[c])}`;
          const x = r.instances.get(id) ?? { name: m.str(T.name[c]), key: T.key[c], front: 0, estimated: 0, samples: 0, back: 0, measured: false };
          x.front += T.ns[c] - below.reduce((a, d) => a + T.ns[d], 0);
          x.estimated += T.estimated_ns[c] - below.reduce((a, d) => a + T.estimated_ns[d], 0);
          x.samples += T.samples[c] - below.reduce((a, d) => a + T.samples[d], 0);
          r.instances.set(id, x);
          instances(c);
        }
      };
      instances(i);
      lines.set(line, r);
    } else if (what === 5) declarations += T.ns[i];
    for (const c of children[i]) if (T.what[c] === 11 || T.what[c] === 6 || T.what[c] === 5) walk(c);
  };
  T.parent.forEach((_, i) => {
    if (T.what[i] === 4 && T.name[i] === file) walk(i);
  });
  return { lines, bodies, declarations };
}

/** The functions defined in a file that units optimize: their optimization, by the line they start at. */
function optimization(m: Model, file: Sid, unit: number | null, bodies: Map<number, Body>) {
  const F = m.view.functions;
  for (let i = 0; i < F.unit.length; i++) {
    // Instances are where the front end has them: where they are requested first.
    if (F.file[i] !== file || F.placed[i] !== file || (unit !== null && F.unit[i] !== unit)) continue;
    const start = F.line[i];
    let b = bodies.get(start);
    if (!b) {
      b = { start, end: start, names: [m.str(F.name[i])], key: F.key[i], front: 0, back: 0, inTree: false };
      bodies.set(start, b);
    }
    // Without the front end's tree (C, say), its body's time is told here.
    if (!b.inTree) b.front += F.body_ns[i];
    if (b.key < 0) b.key = F.key[i];
    b.back += F.passes_ns[i];
  }
}

/** The functions among what lines request first, as the records tell, in the units given: their bodies and optimization. */
function requestedFunctions(m: Model, part: SourcePart, unit: number | null, lines: Map<number, LineRequests>) {
  const R = part.requested;
  R.line.forEach((line, i) => {
    if (unit !== null && R.unit[i] !== unit) return;
    const r = lines.get(line) ?? noRequests();
    lines.set(line, r);
    const key = R.key[i];
    const id = `k${key}`;
    const x = r.instances.get(id) ?? { name: m.str(m.fnMap.get(key)?.name ?? -1) || "?", key, front: 0, estimated: 0, samples: 0, back: 0, measured: false };
    if (!x.measured) Object.assign(x, { front: 0, estimated: 0, samples: 0, measured: true });
    x.front += R.body_ns[i];
    x.back += R.back_ns[i];
    r.back += R.back_ns[i];
    r.instances.set(id, x);
  });
}

function includesOf(part: SourcePart, unit: number | null): Map<number, Include[]> {
  const I = part.includes;
  const out = new Map<number, Include[]>();
  I.line.forEach((line, i) => {
    const of = (us: number[]) => (unit === null ? us : us.filter((u) => u === unit));
    const inc = { file: I.file[i], read: of(I.read[i]), skipped: of(I.skipped[i]) };
    if (inc.read.length + inc.skipped.length === 0) return;
    const list = out.get(line) ?? [];
    list.push(inc);
    out.set(line, list);
  });
  return out;
}

function includersOf(part: SourcePart, unit: number | null): Includer[] {
  const I = part.included_from;
  const of = (us: number[]) => (unit === null ? us : us.filter((u) => u === unit));
  return I.line
    .map((line, i) => ({ file: I.file[i], line, read: of(I.read[i]), skipped: of(I.skipped[i]) }))
    .filter((x) => x.read.length + x.skipped.length > 0);
}

/** Reading (preprocessing) the file itself, without what it includes, in a unit or all. */
function readingOf(m: Model, file: Sid, unit: number | null): number {
  const I = m.view.includes;
  let ns = 0;
  for (const u of unit === null ? m.units : [unit]) {
    const rows = rowsOf(m.includeRows, u);
    for (const i of rows) {
      const p = I.parent[i];
      if (I.file[i] === file) ns += I.preprocess_ns[i];
      // A file's own: without the files it includes.
      if (p >= 0 && I.file[rows[p]] === file) ns -= I.preprocess_ns[i];
    }
  }
  return ns;
}

/**
 * The file's own time, as the Headers list and a header's page have it: reading it, what it declares, its functions'
 * bodies and their optimization; not the instances its lines request, which are where they are requested first.
 */
function ownTime(m: Model, file: Sid, unit: number | null, d: { reading: number; declarations: number; bodies: Map<number, Body> }): string {
  const h = m.headerMap.get(file);
  if (h && unit === null) return headerTime(h, "own", true);
  const t = h && unit !== null ? h.byUnit.get(unit) : undefined;
  if (t) return dur(t.own + t.back.own);
  return dur(d.reading + d.declarations + [...d.bodies.values()].reduce((a, b) => a + b.front + b.back, 0));
}

const REQUESTED = "What this line requests first: the front end's time for the instances of templates and what they need, and optimizing the functions among them, in the units where this line requests them first";

/** The lines the report tells of: where functions start, what lines request, what #includes read. */
function annotated(m: Model, data: { part: SourcePart; lines: Map<number, LineRequests>; bodies: Map<number, Body>; includes: Map<number, Include[]> }, unit: number | null): ListedLine[] {
  const text = data.part.text.split("\n");
  const out: ListedLine[] = [];
  for (const b of data.bodies.values()) {
    if (b.front + b.back <= 0) continue;
    out.push({ line: b.start, kind: "body", label: b.names[0] ?? "?", front: b.front, back: b.back, estimated: false, time: dur(b.front + b.back) });
  }
  for (const [line, r] of data.lines) {
    if (requestTotal(r) <= 0) continue;
    out.push({ line, kind: "requests", label: text[line - 1]?.trim() ?? "", front: r.front, back: r.back, estimated: r.estimated * 2 > r.front, time: requestTime(r) });
  }
  for (const [line, incs] of data.includes) {
    const read = new Set(incs.flatMap((i) => i.read)).size;
    const skipped = new Set(incs.flatMap((i) => i.skipped)).size;
    const words = unit !== null ? (read > 0 ? "read" : "read nothing") : [read > 0 && `read in ${plural(read, "unit")}`, skipped > 0 && `nothing in ${plural(skipped, "unit")}`].filter(Boolean).join(", ");
    out.push({ line, kind: "include", label: incs.map((i) => (i.file >= 0 ? m.fileName(i.file) : "?")).join(", "), gloss: words, front: 0, back: 0, estimated: false, time: "" });
  }
  return out;
}

const KEPT: Record<string, string> = {
  changed: "It changed while the build read it, so it was not kept: what is in it is not known.",
  "not kept": "The session did not keep it.",
  "left out": "This report was written without what is written in the files (--no-sources).",
};

export function SourcePage({ m, row, unit }: { m: Model; row: number; unit: number | null }) {
  const V = m.view;
  const file = V.sources.file[row];
  const kept = V.sources.kept[row];
  const reading = useMemo(() => (file === undefined ? [] : m.unitsReading(file)), [m, file]);
  const [line, setLine] = useState<number | null>(() => Number(query().get("line")) || null);
  // Counted up when a line is chosen from elsewhere (the list, a link), for the code to go to it.
  const [reveal, setReveal] = useState(0);
  // Shown unless hidden: "?lines=0" keeps it hidden.
  const [listed, setListedState] = useState(() => query().get("lines") !== "0");
  const setListed = (on: boolean) => {
    setListedState(on);
    setQuery({ lines: on ? null : "0" });
  };
  const pick = (l: number) => {
    select(l);
    setReveal((n) => n + 1);
  };
  const select = (l: number) => {
    setLine(l);
    setQuery({ line: String(l) });
  };
  useEffect(() => {
    const chosen = () => {
      const l = Number(query().get("line")) || null;
      setLine(l);
      setReveal((n) => n + 1);
    };
    window.addEventListener("hashchange", chosen);
    return () => window.removeEventListener("hashchange", chosen);
  }, []);
  const data = useMemo(() => {
    if (file === undefined || kept !== "") return null;
    const part = m.sourceOf(row);
    const { lines, bodies, declarations } = fromTree(m, m.frontEndOf(unit), file);
    optimization(m, file, unit, bodies);
    requestedFunctions(m, part, unit, lines);
    const ends = new Map<number, number>();
    for (const [start, end] of part.bodies) ends.set(start, Math.max(end, ends.get(start) ?? start));
    for (const b of bodies.values()) b.end = ends.get(b.start) ?? b.start;
    return { part, lines, bodies, declarations, reading: readingOf(m, file, unit), includes: includesOf(part, unit), includers: includersOf(part, unit) };
  }, [m, row, file, kept, unit]);
  const view = useMemo(() => {
    if (!data) return null;
    const notes = new Map<number, LineNote>();
    for (const [l, r] of data.lines) {
      if (requestTotal(r) <= 0) continue;
      const n = r.instances.size + r.others;
      notes.set(l, { time: requestTime(r), note: plural(n, "instance"), title: REQUESTED });
    }
    for (const [l, incs] of data.includes) {
      const read = new Set(incs.flatMap((i) => i.read)).size;
      const skipped = new Set(incs.flatMap((i) => i.skipped)).size;
      const words = unit !== null
        ? read > 0 ? "read here" : "read nothing here: read before"
        : [read > 0 && `read here in ${plural(read, "unit")}`, skipped > 0 && `read nothing here in ${plural(skipped, "unit")}`].filter(Boolean).join(", ");
      const n = notes.get(l) ?? {};
      notes.set(l, { ...n, note: [n.note, words].filter(Boolean).join(" · "), title: [n.title, "Where nothing is read, the file was read before, and an include guard or #pragma once kept it from being read again"].filter(Boolean).join("\n") });
    }
    const bodies: BodyRange[] = [...data.bodies.values()].filter((b) => b.front + b.back > 0).map((b) => ({ start: b.start, end: b.end }));
    // Lines with something of their own: the bodies they start, what they request, the files they include.
    const marked = new Map<number, MarkKind[]>();
    const mark = (l: number, kind: MarkKind) => marked.set(l, [...(marked.get(l) ?? []), kind]);
    for (const [l, b] of data.bodies) if (b.front + b.back > 0) mark(l, "body");
    for (const [l, r] of data.lines) if (requestTotal(r) > 0) mark(l, "requests");
    for (const l of data.includes.keys()) mark(l, "include");
    // The name in an #include line: to the source of the file it names.
    const links = new Map<number, { href: string; title: string }>();
    for (const [l, incs] of data.includes) {
      for (const inc of incs) {
        const to = inc.file >= 0 ? sourceOfFile(m, inc.file, unit) : undefined;
        if (!to) continue;
        links.set(l, { href: to, title: `Open the source of ${m.str(inc.file)}` });
        break;
      }
    }
    return { notes, bodies, marked, links, rows: annotated(m, data, unit) };
  }, [data, unit]);
  if (file === undefined || (unit !== null && unit >= m.nUnits)) return <NotFound />;
  const path = m.str(file);
  const sub = (
    <>
      {unit === null ? <>read by {plural(reading.length, "unit")}</> : <>as <a className="mono" href={href.unit(unit)}>{m.unitName(unit)}</a> read it</>}
    </>
  );
  const chosen = view && line !== null ? view.bodies.filter((b) => b.start <= line && line <= b.end).sort((a, b) => a.end - a.start - (b.end - b.start))[0] ?? null : null;
  const units = reading.length > 1 && kept === "" && (
    <label className="source-units">
      <select value={unit ?? ""} aria-label="The units it is of" onChange={(e) => (location.hash = href.source(row, e.target.value === "" ? null : Number(e.target.value), line ?? undefined))}>
        <option value="">all {reading.length} units, summed</option>
        {reading.map((u) => (
          <option key={u} value={u}>{m.unitName(u)}</option>
        ))}
      </select>
    </label>
  );
  return (
    <div className="page">
      <PageHead kind={m.headerMap.has(file) ? "header" : "source"} title={path} mono sub={sub} views={<FileViews m={m} file={file} unit={unit} shown="source" />} />
      {kept !== "" || !data || !view ? (
        <p className="muted">{KEPT[kept] ?? "What is in it is not in this report."}</p>
      ) : (
        <>
          <Section
            title="Its lines"
            aside={
              <>
                <span className="head-value" title="Its own time, as the Headers list has it: reading it, what it declares, its functions' bodies and optimizing them; not the instances its lines request, which are told apart">
                  {ownTime(m, file, unit, data)}
                </span>
                <div className="source-controls">
                  {units}
                  <nav className="modes source-list-toggle" aria-label="Beside the code">
                    <button className={listed ? "active" : undefined} onClick={() => setListed(!listed)} title="The lines it tells of, in a list beside the code, by line or by time">
                      <Icon name="list" /> Lines
                    </button>
                  </nav>
                </div>
              </>
            }
          >
            <div className="source-bar">
            <LineBar m={m} file={file} line={line} data={data} unit={unit} body={chosen} onClose={() => {
              setLine(null);
              setQuery({ line: null });
            }} />
            </div>
            <div className="source-code">
              <SourceView text={data.part.text} notes={view.notes} marked={view.marked} line={line} body={chosen} reveal={reveal} onSelect={select} links={view.links} />
              {listed && <LineList rows={view.rows} line={line} onPick={pick} />}
            </div>
          </Section>
          <IncludedFrom m={m} unit={unit} includers={data.includers} />
        </>
      )}
    </div>
  );
}

/** The selected line: what it is told of, and the pages of what it is about. While no line is, the file's times. */
function LineBar({ m, file, line, data, unit, body, onClose }: {
  m: Model;
  file: Sid;
  line: number | null;
  data: { part: SourcePart; lines: Map<number, LineRequests>; bodies: Map<number, Body>; includes: Map<number, Include[]>; declarations: number; reading: number };
  unit: number | null;
  body: BodyRange | null;
  onClose: () => void;
}) {
  const sum = (f: (b: Body) => number) => [...data.bodies.values()].reduce((a, b) => a + f(b), 0);
  const asked = line !== null ? data.lines.get(line) : undefined;
  // The page of what the line requests: over all units.
  const chain = useChainPage(m, file, line, !!asked && requestTotal(asked) > 0);
  if (line === null) {
    return (
      <SelectionBar name={unit === null ? "all units" : m.unitName(unit)} mono={unit !== null}>
        {data.reading > 0 && <Fact value={dur(data.reading)} label="reading" title="Preprocessing (and lexing) the file itself, without what it includes" />}
        <Fact value={dur(data.declarations)} label="declarations" title="Parsing what the file declares and defines, outside of function bodies" />
        <Fact value={dur(sum((b) => b.front))} label="bodies" title="The front end in the bodies of the functions defined here (those that are not instances of templates)" />
        <Fact value={dur(sum((b) => b.back))} label="optimization" title="Optimizing the functions defined here, but instances of templates, which are where they are requested first" />
        <Fact value={dur([...data.lines.values()].reduce((a, r) => a + Math.max(0, requestTotal(r)), 0))} label="requested by its lines" kind="aside" title="Apart from its own time: what its lines request first (the front end's time for instances of templates and what they need, and optimizing the functions among them), which depends on what was requested before" />
      </SelectionBar>
    );
  }
  const text = data.part.text.split("\n")[line - 1]?.trim() ?? "";
  const r = data.lines.get(line);
  const incs = data.includes.get(line) ?? [];
  const b = body ? data.bodies.get(body.start) : undefined;
  // A file alone: its source, else the page of its times.
  const fileLink = (file: Sid) => sourceOfFile(m, file, unit) ?? timesLink(m, file);
  const links = [
    ...(chain ? [
      <a key="c" className="source-detail-link" href={chain} title="What this line requests, and all that requests in turn, over all units">
        <Icon name="requests" />
        <span className="source-link-name">requests</span>
      </a>,
    ] : []),
    ...incs.flatMap((inc, i) => {
      const to = inc.file >= 0 ? fileLink(inc.file) : undefined;
      return to ? [
        <a key={"i" + i} className="source-detail-link" href={to} title={`Open ${m.str(inc.file)}`}>
          <Icon name="include" />
          <span className="source-link-name mono">{m.fileName(inc.file).split("/").pop()}</span>
        </a>,
      ] : [];
    }),
    ...(b && b.key >= 0 && m.fnMap.has(b.key) ? [
      <a key="f" className="source-detail-link" href={href.fn(b.key)} title={`Open the page of ${b.names[0]}`}>
        <Icon name="body" />
        <span className="source-link-name mono"><CppName parts={functionParts(b.names[0])} /></span>
      </a>,
    ] : []),
  ];
  const read = new Set(incs.flatMap((i) => i.read)).size;
  const skipped = new Set(incs.flatMap((i) => i.skipped)).size;
  return (
    <SelectionBar kind={`line ${line}`} name={text || <span className="muted">(empty)</span>} title={text} mono links={links} onClose={onClose}>
      {r && requestTotal(r) > 0 && (
        <>
          <Fact value={requestTime(r)} label="requested here" title={REQUESTED} />
          <Fact value={partlyEstimated(r.front, r.estimated, r.samples)} label="front end" title="Of it, the front end's time for the instances and what they need" />
          {r.back > 0 && <Fact value={dur(r.back)} label="optimization" title="Of it, optimizing the functions among them" />}
          <Fact value={r.instances.size + r.others} label={r.instances.size + r.others === 1 ? "instance" : "instances"} />
        </>
      )}
      {incs.length > 0 && (unit !== null
        ? <Fact value={read > 0 ? "read" : "already read"} label={read > 0 ? "the file here" : ""} title="Where nothing is read, the file was read before, and an include guard or #pragma once kept it from being read again" />
        : <>
            <Fact value={read} label="units read it here" />
            <Fact value={skipped} label="read nothing here" title="Units that read the file before: an include guard or #pragma once kept it from being read again" />
          </>)}
      {b && body && (
        <>
          <Fact value={dur(b.front)} label="its body" title={`The front end in the body of ${b.names.join(", ")} (lines ${b.start}–${b.end})`} />
          {b.back > 0 && <Fact value={dur(b.back)} label="optimizing it" title={`Optimizing ${b.names.join(", ")}`} />}
        </>
      )}
      {!(r && requestTotal(r) > 0) && incs.length === 0 && !b && <span className="im-fact">nothing told of this line</span>}
    </SelectionBar>
  );
}
