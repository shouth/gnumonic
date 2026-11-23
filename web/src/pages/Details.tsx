// SPDX-License-Identifier: Apache-2.0
//
// One unit, one function or template, one header.

import { useMemo } from "react";
import { limitNote, rowsOf, type FnEntry, type GroupEntry, type Model, type PerUnit } from "../data/model";
import { abbreviate, basename, bytes, dur, pct, size } from "../format";
import { href } from "../route";
import { Table } from "../components/Table";
import { Timeline } from "../components/Timeline";
import { PageHead, Section } from "../components/ui";
import { UnitBars } from "../components/UnitBars";
import { TimeTree } from "../components/TimeTree";
import { fileTree, functionPassTree, passTree, unitTree } from "../data/flame";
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
  // The trees' blocks are what is open and selected: keep them across renders.
  const tree = useMemo(() => (u < m.nUnits ? unitTree(m, u) : null), [m, u]);
  const passes = useMemo(() => (u < m.nUnits ? passTree(m, u) : null), [m, u]);
  if (!tree || !passes) return <NotFound />;
  const V = m.view;
  const U = V.units;
  const wall = m.wall(u);
  const self = new Map([[u, wall]]);
  return (
    <div className="page">
      <PageHead kind="unit" title={m.unitName(u)} mono sub={U.errors[u] ? <span className="err">The compiler reported errors.</span> : undefined} />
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
      <Section
        title="Optimization by pass"
        note="GCC's passes nested as in its pipeline, each with the time it took in this unit; it includes passes that run on the unit as a whole (IPA)."
      >
        <TimeTree key={"passes" + u} m={m} root={passes} unit={u} initiallyOpen={() => true} />
      </Section>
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
      <Optimization m={m} total={grp.total} repeated={grp.repeated} units={grp.units} />
      <ByPass m={m} keys={grp.keys} label={m.str(grp.group)} total={grp.total} several={grp.keys.length > 1} />
      {!single && <Instances m={m} grp={grp} />}
    </div>
  );
}

/** Optimization time of a function or template: its total, and each unit's part on the build's timeline. */
/** The passes a function (or the instances of a template) spent its optimization time in. */
function ByPass({ m, keys, label, total, several }: { m: Model; keys: number[]; label: string; total: number; several: boolean }) {
  const root = useMemo(() => functionPassTree(m, keys, label, total), [m, keys, label, total]);
  if (!m.view.pass_tree || root.children.length === 0) return null;
  return (
    <Section
      title="Optimization by pass"
      note={
        <>
          The passes {several ? "its instances spent" : "it spent"} this time in, nested as in GCC's pipeline and summed over units; at every level, as many as
          the report keeps.
        </>
      }
    >
      <TimeTree key={keys.join(",")} m={m} root={root} initiallyOpen={() => true} />
    </Section>
  );
}

function Optimization({ m, total, repeated, units }: { m: Model; total: number; repeated: number; units: PerUnit }) {
  return (
    <Section
      title="Optimization"
      aside={<span className="head-value" title="Optimization pass time, summed over units">{dur(total)}</span>}
      note={
        <>
          Summed over the {units.size} of {m.nUnits} units optimizing it; {pct(total, m.view.build.compiler_wall_ns)} of compile time.{" "}
          {repeated ? <>{dur(repeated)} of it is beyond optimizing each function once.</> : <>Optimized in one unit only.</>}
        </>
      }
    >
      <UnitBars m={m} values={units} label="all units" total={total} measure="optimization" partition lane={8} />
    </Section>
  );
}

/** An instance's name without the part its template shares with all others. */
function InstanceName({ name, prefix }: { name: string; prefix: string }) {
  const short = prefix && name.startsWith(prefix) ? name.slice(prefix.length) : null;
  return (
    <span className="mono" title={name}>
      {short !== null ? (
        <>
          <span className="muted">…</span>
          {short}
        </>
      ) : (
        name
      )}
    </span>
  );
}

function Instances({ m, grp }: { m: Model; grp: GroupEntry }) {
  const rows = useMemo(() => grp.keys.map((k) => m.fnMap.get(k)!), [m, grp]);
  // The template's name up to its first argument list.
  const group = m.str(grp.group);
  const prefix = grp.isTemplate && group.includes("<") ? group.slice(0, group.indexOf("<")) : "";
  return (
    <Section title="Instances" note="Each distinct function, summed over the units optimizing it">
      <Table<FnEntry>
        rows={rows}
        rowKey={(f) => f.key}
        href={(f) => href.fn(grp.group, f.key)}
        noun="instances"
        sort="time"
        limit={10}
        search={(f) => m.str(f.name)}
        columns={[
          { id: "name", label: "Function", value: (f) => m.str(f.name), render: (f) => <InstanceName name={m.str(f.name)} prefix={prefix} /> },
          { id: "time", label: "Optimization", num: true, bar: true, value: (f) => f.total, render: (f) => dur(f.total) },
          { id: "rep", label: "Repeated", num: true, value: (f) => f.repeated, render: (f) => (f.repeated ? dur(f.repeated) : "–") },
          { id: "units", label: "Units", num: true, width: "70px", value: (f) => f.units.size },
          { id: "at", label: "Defined at", width: "minmax(0, 0.3fr)", value: (f) => `${m.str(f.file)}:${f.line}`, render: (f) => <span className="muted" title={`${m.str(f.file)}:${f.line}`}>{basename(m.str(f.file))}:{f.line}</span> },
        ]}
      />
    </Section>
  );
}

export function FunctionPage({ m, g, k }: { m: Model; g: number; k: number }) {
  const f = m.fnMap.get(k);
  const grp = m.groupMap.get(g);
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
      <Optimization m={m} total={f.total} repeated={f.repeated} units={f.units} />
      <ByPass m={m} keys={[f.key]} label={m.str(f.name)} total={f.total} several={false} />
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
  const bodiesCut = m.view.limits?.find(([name]) => name === "body-files")?.[1] != null;
  if (!h) return <NotFound />;
  const inC = [...h.units.keys()].some((u) => m.str(m.view.units.frontend[u]) === "cc1");
  return (
    <div className="page">
      <PageHead kind="header" title={m.str(file)} mono />
      <Section
        title="Preprocessing"
        aside={<span className="head-value" title="Preprocessing time, including the headers it includes, summed over units">{dur(h.preprocess)}</span>}
        note={<>Including the headers it includes, summed over the {h.units.size} of {m.nUnits} units including it.</>}
      >
        <UnitBars m={m} values={h.units} label="all units" total={h.preprocess} measure="preprocessing" partition lane={8} />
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
      {functions && (
        <Section
          title="Functions defined here"
          aside={<span className="head-value" title="The front end's time in the bodies of the functions defined in this file, and the time of the optimization passes run on them, summed over units">{dur(functions.value)}</span>}
          note={
            <>
              The front end's time in the bodies of the functions defined in this file, and the time of the optimization passes run on them, summed over
              units. It tells where the code is written, not what removing an include would save.
              {inC && <> In C, the front end's time in them is part of preprocessing.</>}
              {bodiesCut && <> {limitNote(m.view, "body-files", "files under each kind of body, the largest first")}</>}
            </>
          }
        >
          <TimeTree key={"functions" + file} m={m} root={functions} />
        </Section>
      )}
    </div>
  );
}
