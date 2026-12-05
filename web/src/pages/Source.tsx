// SPDX-License-Identifier: Apache-2.0
//
// A file of the project as the build read it, with what its lines took: what
// each requests (instances of templates), the bodies of the functions in it,
// and what its #include directives read; over all units or in one.

import { useEffect, useMemo, useState } from "react";
import { LineList, type ListedLine } from "../components/LineList";
import { SourceView, type BodyRange, type LineNote, type MarkKind } from "../components/SourceView";
import { Table } from "../components/Table";
import { CppName, Fact, Icon, Name, NotFound, PageHead, Section, SelectionBar } from "../components/ui";
import { dur, functionParts, partlyEstimated, pathParts, plural } from "../format";
import { query, setQuery } from "../route";
import { useNamed } from "./hooks";

/** Where a file's source is shown, in a unit or all (''), at a line. */
export function sourceHref(file: string, unit = "", line?: number): string {
  return (unit ? `#/sources/${file}/units/${unit}` : `#/sources/${file}`) + (line ? `?line=${line}` : "");
}

interface FileRow {
  file: string;
  path: string;
  project: boolean;
  kept: string | null;
  header: boolean;
  own_ns: number | null;
  est_ns: number | null;
  est_samples: number | null;
}

interface PartRow {
  part: "body" | "requests" | "declarations" | "reading";
  line: number | null;
  end_line: number | null;
  function: string | null;
  name: string | null;
  front_ns: number;
  back_ns: number;
  est_ns: number;
  samples: number;
  instances: number;
}

interface IncludeRow {
  line: number;
  file: string | null;
  name: string;
  kept: boolean;
  read: number;
  skipped: number;
}

interface IncluderRow {
  file: string;
  path: string;
  kept: boolean;
  line: number;
  read: number;
  skipped: number;
}

/** A function whose body starts at a line: its front end in it, and its optimization. */
interface Body {
  start: number;
  end: number;
  names: string[];
  function: string | null;
  front: number;
  back: number;
}

const KEPT: Record<string, string> = {
  changed: "It changed while the build read it, so it was not kept: what is in it is not known.",
  unreadable: "The session could not read it.",
};

const REQUESTED = "What this line requests first: the front end's time for the instances of templates and what they need, and optimizing the functions among them, in the units where this line requests them first";

const requestTime = (r: PartRow) => partlyEstimated(r.front_ns + r.back_ns, r.est_ns, r.samples);

export function SourcePage({ file, unit }: { file: string; unit: string }) {
  const rows = useNamed<FileRow>("source", { file });
  const text = useNamed<{ line: number; text: string }>("source_text", { file });
  const units = useNamed<{ unit: string; name: string }>("source_units", { file });
  const parts = useNamed<PartRow>("source_parts", { file, unit });
  const includes = useNamed<IncludeRow>("source_includes", { file, unit });
  const includers = useNamed<IncluderRow>("source_includers", { file, unit });
  const [line, setLine] = useState<number | null>(() => Number(query().get("line")) || null);
  // Counted up when a line is chosen from elsewhere (the list, a link), for the code to go to it.
  const [reveal, setReveal] = useState(0);
  // Shown unless hidden: "?lines=0" keeps it hidden.
  const [listed, setListedState] = useState(() => query().get("lines") !== "0");
  const setListed = (on: boolean) => {
    setListedState(on);
    setQuery({ lines: on ? null : "0" });
  };
  const select = (l: number) => {
    setLine(l);
    setQuery({ line: String(l) });
  };
  const pick = (l: number) => {
    select(l);
    setReveal((n) => n + 1);
  };
  useEffect(() => {
    const chosen = () => {
      setLine(Number(query().get("line")) || null);
      setReveal((n) => n + 1);
    };
    window.addEventListener("hashchange", chosen);
    return () => window.removeEventListener("hashchange", chosen);
  }, []);

  const data = useMemo((): Data | null => {
    if (!text || !parts || !includes) return null;
    const bodies = new Map<number, Body>();
    for (const p of parts) {
      if (p.part !== "body" || p.line === null) continue;
      const b = bodies.get(p.line) ?? { start: p.line, end: p.end_line ?? p.line, names: [], function: p.function, front: 0, back: 0 };
      b.names.push(p.name ?? "?");
      b.end = Math.max(b.end, p.end_line ?? p.line);
      b.front += p.front_ns;
      b.back += p.back_ns;
      bodies.set(p.line, b);
    }
    const lines = new Map(parts.filter((p) => p.part === "requests" && p.line !== null && p.front_ns + p.back_ns > 0).map((p) => [p.line!, p]));
    const byLine = new Map<number, IncludeRow[]>();
    for (const i of includes) byLine.set(i.line, [...(byLine.get(i.line) ?? []), i]);
    const sum = (part: string) => parts.filter((p) => p.part === part).reduce((a, p) => a + p.front_ns, 0);
    const declarations = parts.find((p) => p.part === "declarations");
    return {
      text: text.map((t) => t.text).join("\n"),
      lines: text.map((t) => t.text),
      bodies,
      requests: lines,
      includes: byLine,
      reading: sum("reading"),
      declarations: declarations?.front_ns ?? 0,
      declarationsEst: declarations?.est_ns ?? 0,
      declarationsSamples: declarations?.samples ?? 0,
    };
  }, [text, parts, includes]);

  const view = useMemo(() => {
    if (!data) return null;
    const notes = new Map<number, LineNote>();
    for (const [l, r] of data.requests) notes.set(l, { time: requestTime(r), note: plural(r.instances, "instance"), title: REQUESTED });
    for (const [l, incs] of data.includes) {
      const read = incs.reduce((a, i) => a + i.read, 0);
      const skipped = incs.reduce((a, i) => a + i.skipped, 0);
      const words = unit
        ? read > 0
          ? "read here"
          : "read nothing here: read before"
        : [read > 0 && `read here in ${plural(read, "unit")}`, skipped > 0 && `read nothing here in ${plural(skipped, "unit")}`].filter(Boolean).join(", ");
      const n = notes.get(l) ?? {};
      notes.set(l, {
        ...n,
        note: [n.note, words].filter(Boolean).join(" · "),
        title: [n.title, "Where nothing is read, the file was read before, and an include guard or #pragma once kept it from being read again"].filter(Boolean).join("\n"),
      });
    }
    const shown = [...data.bodies.values()].filter((b) => b.front + b.back > 0);
    const bodies: BodyRange[] = shown.map((b) => ({ start: b.start, end: b.end }));
    // Lines with something of their own: the bodies they start, what they request, the files they include.
    const marked = new Map<number, MarkKind[]>();
    const mark = (l: number, kind: MarkKind) => marked.set(l, [...(marked.get(l) ?? []), kind]);
    for (const b of shown) mark(b.start, "body");
    for (const l of data.requests.keys()) mark(l, "requests");
    for (const l of data.includes.keys()) mark(l, "include");
    // The name in an #include line: to the source of the file it names.
    const links = new Map<number, { href: string; title: string }>();
    for (const [l, incs] of data.includes) {
      const to = incs.find((i) => i.kept && i.file);
      if (to) links.set(l, { href: sourceHref(to.file!, unit), title: `Open the source of ${to.name}` });
    }
    const rows: ListedLine[] = [
      ...shown.map((b) => ({ line: b.start, kind: "body" as const, label: b.names[0] ?? "?", front: b.front, back: b.back, estimated: false, time: dur(b.front + b.back) })),
      ...[...data.requests].map(([l, r]) => ({ line: l, kind: "requests" as const, label: data.lines[l - 1]?.trim() ?? "", front: r.front_ns, back: r.back_ns, estimated: r.est_ns * 2 > r.front_ns, time: requestTime(r) })),
      ...[...data.includes].map(([l, incs]) => {
        const read = incs.reduce((a, i) => a + i.read, 0);
        const skipped = incs.reduce((a, i) => a + i.skipped, 0);
        const words = unit ? (read > 0 ? "read" : "read nothing") : [read > 0 && `read in ${plural(read, "unit")}`, skipped > 0 && `nothing in ${plural(skipped, "unit")}`].filter(Boolean).join(", ");
        return { line: l, kind: "include" as const, label: incs.map((i) => i.name).join(", "), gloss: words, front: 0, back: 0, estimated: false, time: "" };
      }),
    ];
    return { notes, bodies, marked, links, rows };
  }, [data, unit]);

  if (rows === null || units === null) return <div className="splash loading muted">Loading…</div>;
  const f = rows[0];
  if (!f || (unit && !units.some((u) => u.unit === unit))) return <NotFound />;
  const unitName = units.find((u) => u.unit === unit)?.name;
  const times = f.header ? `#/headers/${file}` : units.length === 1 ? `#/units/${units[0].unit}` : `#/units?q=${encodeURIComponent(f.path)}`;
  const own = () => {
    if (f.header && !unit && f.own_ns !== null) return partlyEstimated(f.own_ns, f.est_ns ?? 0, f.est_samples ?? 0);
    if (!data) return "";
    return dur(data.reading + data.declarations + [...data.bodies.values()].reduce((a, b) => a + b.front + b.back, 0));
  };
  const chosen = view && line !== null ? (view.bodies.filter((b) => b.start <= line && line <= b.end).sort((a, b) => a.end - a.start - (b.end - b.start))[0] ?? null) : null;
  const unitChoice = units.length > 1 && f.kept === "kept" && (
    <label className="source-units">
      <select value={unit} aria-label="The units it is of" onChange={(e) => (location.hash = sourceHref(file, e.target.value, line ?? undefined))}>
        <option value="">all {units.length} units, summed</option>
        {units.map((u) => (
          <option key={u.unit} value={u.unit}>
            {u.name}
          </option>
        ))}
      </select>
    </label>
  );
  return (
    <div className="page">
      <PageHead
        kind={f.header ? "header" : "source"}
        title={f.path}
        mono
        sub={
          unit ? (
            <>
              as <a className="mono" href={`#/units/${unit}`}>{unitName}</a> read it
            </>
          ) : (
            <>read by {plural(units.length, "unit")}</>
          )
        }
        views={<FileViews times={unit && !f.header ? `#/units/${unit}` : times} source={sourceHref(file, unit)} shown="source" />}
      />
      {f.kept !== "kept" ? (
        <p className="muted">{KEPT[f.kept ?? ""] ?? "The session did not keep what is in it."}</p>
      ) : !data || !view ? (
        <div className="splash loading muted">Loading…</div>
      ) : (
        <>
          <Section
            title="Its lines"
            aside={
              <>
                <span className="head-value" title="Its own time, as the Headers list has it: reading it, what it declares, its functions' bodies and optimizing them; not the instances its lines request, which are told apart">
                  {own()}
                </span>
                <div className="source-controls">
                  {unitChoice}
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
              <LineBar
                file={file}
                line={line}
                data={data}
                unit={unit}
                unitName={unitName}
                body={chosen}
                onClose={() => {
                  setLine(null);
                  setQuery({ line: null });
                }}
              />
            </div>
            <div className="source-code">
              <SourceView text={data.text} notes={view.notes} marked={view.marked} line={line} body={chosen} reveal={reveal} onSelect={select} links={view.links} />
              {listed && <LineList rows={view.rows} line={line} onPick={pick} />}
            </div>
          </Section>
          {includers && <IncludedFrom unit={unit} includers={includers} />}
        </>
      )}
    </div>
  );
}

/** The two pages of a file of the project, its times and its source, one of which is shown. */
export function FileViews({ times, source, shown }: { times: string; source: string; shown: "times" | "source" }) {
  const views = [
    { id: "times", label: "Times", to: times, title: "What compiling it took" },
    { id: "source", label: "Source", to: source, title: "What is in it, as the build read it, with what its lines took" },
  ];
  return (
    <nav className="modes page-views" aria-label="Show the file's">
      {views.map((v) => (
        <a key={v.id} href={v.to} className={v.id === shown ? "active" : undefined} title={v.title}>
          {v.label}
        </a>
      ))}
    </nav>
  );
}

/** What the page shows of a file. */
interface Data {
  text: string;
  lines: string[];
  bodies: Map<number, Body>;
  requests: Map<number, PartRow>;
  includes: Map<number, IncludeRow[]>;
  reading: number;
  declarations: number;
  declarationsEst: number;
  declarationsSamples: number;
}

/** The selected line: what it is told of, and the pages of what it is about. While no line is, the file's times. */
function LineBar({ file, line, data, unit, unitName, body, onClose }: { file: string; line: number | null; data: Data; unit: string; unitName?: string; body: BodyRange | null; onClose: () => void }) {
  const sum = (f: (b: Body) => number) => [...data.bodies.values()].reduce((a, b) => a + f(b), 0);
  if (line === null) {
    return (
      <SelectionBar name={unit ? unitName ?? "" : "all units"} mono={!!unit}>
        {data.reading > 0 && <Fact value={dur(data.reading)} label="reading" title="Preprocessing (and lexing) the file itself, without what it includes" />}
        <Fact value={partlyEstimated(data.declarations, data.declarationsEst, data.declarationsSamples)} label="declarations" title="Parsing what the file declares and defines, outside of function bodies" />
        <Fact value={dur(sum((b) => b.front))} label="bodies" title="The front end in the bodies of the functions defined here (those that are not instances of templates)" />
        <Fact value={dur(sum((b) => b.back))} label="optimization" title="Optimizing the functions defined here, but instances of templates, which are where they are requested first" />
        <Fact
          value={dur([...data.requests.values()].reduce((a, r) => a + r.front_ns + r.back_ns, 0))}
          label="requested by its lines"
          kind="aside"
          title="Apart from its own time: what its lines request first (the front end's time for instances of templates and what they need, and optimizing the functions among them), which depends on what was requested before"
        />
      </SelectionBar>
    );
  }
  const text = data.lines[line - 1]?.trim() ?? "";
  const r = data.requests.get(line);
  const incs = data.includes.get(line) ?? [];
  const b = body ? data.bodies.get(body.start) : undefined;
  const links = [
    ...(r
      ? [
          <a key="c" className="source-detail-link" href={`#/requests/${file}/${line}`} title="What this line requests, and all that requests in turn, over all units">
            <Icon name="requests" />
            <span className="source-link-name">requests</span>
          </a>,
        ]
      : []),
    ...incs.flatMap((inc, i) =>
      inc.file
        ? [
            <a key={"i" + i} className="source-detail-link" href={inc.kept ? sourceHref(inc.file, unit) : `#/headers/${inc.file}`} title={`Open ${inc.name}`}>
              <Icon name="include" />
              <span className="source-link-name mono">{inc.name.split("/").pop()}</span>
            </a>,
          ]
        : [],
    ),
    ...(b && b.function
      ? [
          <a key="f" className="source-detail-link" href={`#/functions/${b.function}`} title={`Open the page of ${b.names[0]}`}>
            <Icon name="body" />
            <span className="source-link-name mono">
              <CppName parts={functionParts(b.names[0])} />
            </span>
          </a>,
        ]
      : []),
  ];
  const read = incs.reduce((a, i) => a + i.read, 0);
  const skipped = incs.reduce((a, i) => a + i.skipped, 0);
  return (
    <SelectionBar kind={`line ${line}`} name={text || <span className="muted">(empty)</span>} title={text} mono links={links} onClose={onClose}>
      {r && (
        <>
          <Fact value={requestTime(r)} label="requested here" title={REQUESTED} />
          <Fact value={partlyEstimated(r.front_ns, r.est_ns, r.samples)} label="front end" title="Of it, the front end's time for the instances and what they need" />
          {r.back_ns > 0 && <Fact value={dur(r.back_ns)} label="optimization" title="Of it, optimizing the functions among them" />}
          <Fact value={r.instances} label={r.instances === 1 ? "instance" : "instances"} />
        </>
      )}
      {incs.length > 0 &&
        (unit ? (
          <Fact value={read > 0 ? "read" : "already read"} label={read > 0 ? "the file here" : ""} title="Where nothing is read, the file was read before, and an include guard or #pragma once kept it from being read again" />
        ) : (
          <>
            <Fact value={read} label="units read it here" />
            <Fact value={skipped} label="read nothing here" title="Units that read the file before: an include guard or #pragma once kept it from being read again" />
          </>
        ))}
      {b && body && (
        <>
          <Fact value={dur(b.front)} label="its body" title={`The front end in the body of ${b.names.join(", ")} (lines ${b.start}–${b.end})`} />
          {b.back > 0 && <Fact value={dur(b.back)} label="optimizing it" title={`Optimizing ${b.names.join(", ")}`} />}
        </>
      )}
      {!r && incs.length === 0 && !b && <span className="im-fact">nothing told of this line</span>}
    </SelectionBar>
  );
}

/** Below the code: the lines of other files that include it, each leading to its source there. */
function IncludedFrom({ unit, includers }: { unit: string; includers: IncluderRow[] }) {
  if (includers.length === 0) return null;
  return (
    <Section title="Included from" aside={<span className="head-value" title="The #include lines of other files that name it">{plural(includers.length, "line")}</span>}>
      <Table<IncluderRow>
        rows={includers}
        rowKey={(x) => `${x.file}:${x.line}`}
        href={(x) => (x.kept ? sourceHref(x.file, unit, x.line) : undefined)}
        noun="lines"
        sort="read"
        limit={8}
        columns={[
          { id: "name", label: "Line", value: (x) => `${x.path}:${x.line}`, render: (x) => <span className="mono" title={`${x.path}:${x.line}`}><Name parts={pathParts(`${x.path}:${x.line}`)} /></span> },
          unit
            ? { id: "read", label: "Here", num: true, width: "140px", value: (x) => x.read, render: (x) => (x.read ? "read it" : "already read") }
            : { id: "read", label: "Read it here", num: true, width: "120px", title: "Units whose compilers read it at this line; in the others it names it, the file was read before", value: (x) => x.read, render: (x) => `${x.read} of ${x.read + x.skipped}` },
        ]}
      />
    </Section>
  );
}
