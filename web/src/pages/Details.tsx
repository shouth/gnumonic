// SPDX-License-Identifier: Apache-2.0
//
// One unit, one function or template, one header.

import { useMemo, type ReactNode } from "react";
import { rowsOf, type Model, type PerUnit } from "../data/model";
import { abbreviate, bytes, dur, pct, size } from "../format";
import { href } from "../route";
import { Table } from "../components/Table";
import { IncludeMap } from "../components/IncludeMap";
import { buildIncludeMap, mapAround, mapOfUnit } from "../data/includeMap";
import { Timeline } from "../components/Timeline";
import { PageHead, Section } from "../components/ui";
import { UnitBars } from "../components/UnitBars";
import { TimeTree } from "../components/TimeTree";
import { fileTree, functionTree, groupTree, unitTree, type FlameNode } from "../data/flame";
import { Timevars } from "../components/Timevars";

function NotFound() {
  return (
    <div className="page">
      <PageHead title="Not found" />
      <p>
        <a href={href.overview}>Back to the overview</a>
      </p>
    </div>
  );
}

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
          {compiles > 1 && <>One of {compiles} compiles of {m.str(U.source[u])}. </>}
          {U.errors[u] && <span className="err">The compiler reported errors.</span>}
        </>
      } />
      <Section
        title="Wall"
        aside={<span className="head-value" title="From the start to the end of the compiler run">{dur(wall)}</span>}
        note={
          <>
            From {dur(U.start_ns[u])} to {dur(U.end_ns[u])} after the build started; {pct(wall, V.build.wall_ns)} of the build's wall time.
          </>
        }
      >
        <Timeline m={m} highlight={{ units: self, label: "wall" }} lane={8} />
        <p className="facts-line">
          <span title="User and system time of the compiler run">
            CPU <b>{dur(U.cpu_ns[u])}</b>
          </span>
          <span title="Peak resident set size of the compiler run">
            Peak memory <b>{bytes(U.peak_rss_bytes[u])}</b>
          </span>
          <span title="The build's wall time, each instant divided among the compilers running then">
            Share of the build <b>{dur(U.share_ns[u])}</b>
          </span>
        </p>
      </Section>
      <Section title="Inside this unit" note="Measured time, each part under the one it belongs to: the phases in the order GCC runs them, then headers and functions.">
        <TimeTree key={u} m={m} root={tree} unit={u} />
      </Section>
      {graph && (
        <Section
          title="Includes"
          note="The #include directives in the project's files, also those that read nothing because the file was already read. Headers from outside are shown where the project includes them."
        >
          <IncludeMap key={"includes" + u} m={m} graph={graph} single />
        </Section>
      )}
      <Timevars m={m} unit={u} />
      <Section title="Compiler command">
        <details>
          <summary className="muted">Show</summary>
          <pre className="cmd mono">{U.argv[u].map(m.str).join(" ")}</pre>
        </details>
      </Section>
    </div>
  );
}

function DefinedIn({ m, file, line }: { m: Model; file: number; line?: number }) {
  const path = m.str(file);
  if (!path) return <span className="muted">unknown</span>;
  const text = line !== undefined ? `${path}:${line}` : path;
  return m.headerMap.has(file) ? <a className="mono" href={href.header(file)}>{text}</a> : <span className="mono">{text}</span>;
}

export function GroupPage({ m, g }: { m: Model; g: number }) {
  const grp = m.groupMap.get(g);
  const tree = useMemo(() => (grp ? groupTree(m, grp) : null), [m, grp]);
  if (!grp) return <NotFound />;
  // A function that is the only one of its name has no separate instance page.
  const single = !grp.isTemplate && grp.keys.length === 1 ? m.fnMap.get(grp.keys[0])! : null;
  return (
    <div className="page">
      <PageHead kind={grp.isTemplate ? "template" : "function"} title={m.str(grp.group)} mono sub={
        <>
        Defined in <DefinedIn m={m} file={grp.file} line={single?.line} />
        {grp.isTemplate && <>. Template arguments are collapsed: its {grp.keys.length} instances are grouped.</>}
        </>
      } />
      {tree && (
        <TimeOf
          key={g}
          m={m}
          root={tree}
          note={
            <>
              <Share m={m} total={grp.total} repeated={grp.repeated} units={grp.units} />
              <br />
              The front end's time in {single ? "its body" : grp.isTemplate ? "the bodies of its instances (not in the template's definition)" : "their bodies"}, and
              the optimization passes run on {single ? "it" : "them"}. Each unit does its own; {single ? "the totals are" : "a function's row is"} the sum over its units.
            </>
          }
        />
      )}
    </div>
  );
}

/** What a function or the functions of a group took, as a part of the tree of all time. */
function TimeOf({ m, root, note }: { m: Model; root: FlameNode; note: ReactNode }) {
  if (root.children.length === 0) return null;
  return (
    <Section
      title="Front end and optimization"
      aside={<span className="head-value" title="The front end's time in the bodies, and the time of the optimization passes, summed over units">{dur(root.value)}</span>}
      note={note}
    >
      <TimeTree m={m} root={root} />
    </Section>
  );
}

/** How much of the build the optimization of a function or template is, and how often it is done. */
function Share({ m, total, repeated, units }: { m: Model; total: number; repeated: number; units: PerUnit }) {
  return (
    <>
      Optimized in {units.size} of {m.nUnits} units: {dur(total)}, {pct(total, m.view.build.compiler_wall_ns)} of compile time.{" "}
      {repeated ? <>{dur(repeated)} of that is beyond optimizing each function once.</> : units.size > 1 && <>No function is optimized in more than one unit.</>}
    </>
  );
}

export function FunctionPage({ m, g, k }: { m: Model; g: number; k: number }) {
  const f = m.fnMap.get(k);
  const grp = m.groupMap.get(g);
  const tree = useMemo(() => (f ? functionTree(m, f) : null), [m, f]);
  if (!f || !grp) return <NotFound />;
  return (
    <div className="page">
      <PageHead kind="function" title={m.str(f.name)} mono sub={
        <>
        Defined at <DefinedIn m={m} file={f.file} line={f.line} />
        {(grp.isTemplate || grp.keys.length > 1) && (
          <>
            . {grp.isTemplate ? "Instance of" : "One of the functions named"}{" "}
            <a className="mono" href={href.group(grp.group)}>{abbreviate(m.str(grp.group), 60)}</a> ({grp.keys.length})
          </>
        )}
        </>
      } />
      {tree && <TimeOf key={k} m={m} root={tree} note={
        <>
          <Share m={m} total={f.total} repeated={f.repeated} units={f.units} />
          <br />
          The front end's time in its body, and the optimization passes run on it, unit by unit. The totals are the sums over the units.
        </>
      } />}
    </div>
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
  const by = useMemo(() => {
    const units = [...m.belowByUnit(file)];
    const at = (pick: (t: { own: number; total: number }) => number) => new Map(units.map(([u, t]) => [u, pick(t)]));
    return { total: at((t) => t.total), own: at((t) => t.own) };
  }, [m, file]);
  const around = useMemo(() => {
    const map = buildIncludeMap(m);
    return map && mapAround(map, file);
  }, [m, file]);
  if (!h) return <NotFound />;
  const sum = (v: Map<number, number>) => [...v.values()].reduce((a, b) => a + b, 0);
  const below = sum(by.total);
  const own = sum(by.own);
  const inC = [...h.units].some((u) => m.str(m.view.units.frontend[u]) === "cc1");
  return (
    <div className="page">
      <PageHead kind="header" title={m.str(file)} mono />
      <Section
        title="Preprocessing below it"
        aside={<span className="head-value" title="Preprocessing the file and all it includes, summed over units">{dur(below)}</span>}
        note={
          <>
            Reading it and all it includes, also what was already read, in the {by.total.size} of {m.nUnits} units whose includes lead to it. The solid part is the
            file itself: {dur(own)}; the hatched part is the files it includes, which others may include too. It is not what leaving it out would save.
          </>
        }
      >
        <UnitBars m={m} values={by.total} own={by.own} label="all units" total={below} partition />
        <p className="facts-line">
          <span title="Size of the file alone">
            Size <b>{h.bytes != null ? size(h.bytes) : "unknown"}</b>
          </span>
          {h.cost && (
            <span title="Compile time of the header on its own, measured by gnumonic headers">
              Compiled alone <b>{h.cost.standalone_ns != null ? dur(h.cost.standalone_ns) : "–"}</b>
              {h.cost.error && <> ({h.cost.error})</>}
            </span>
          )}
        </p>
      </Section>
      {around ? (
        <Section
          title="Includes around it"
          note="The includes of the project's files that lead to it and those it leads to, also those that read nothing because the file was already read."
        >
          <IncludeMap key={file} m={m} graph={around} focus={file} keep={40} />
        </Section>
      ) : (
      <Section title="Included from" note="Files that include it directly">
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
          title="Functions defined here"
          aside={<span className="head-value" title="The front end's time in the bodies of the functions defined in this file, and the time of the optimization passes run on them, summed over units">{dur(functions.value)}</span>}
          note={
            <>
              The front end's time in the bodies of the functions defined in this file, and the time of the optimization passes run on them, summed over
              units. It tells where the code is written, not what removing an include would save.
              {inC && <> In C, the front end's time in them is part of preprocessing.</>}
            </>
          }
        >
          <TimeTree key={"functions" + file} m={m} root={functions} />
        </Section>
      )}
    </div>
  );
}
