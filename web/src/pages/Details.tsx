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
import { Fact, PageHead, Section } from "../components/ui";
import { UnitBars } from "../components/UnitBars";
import { TimeTree } from "../components/TimeTree";
import { fileTree, functionTree, groupTree, mainPasses, unitTree, type FlameNode } from "../data/flame";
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
          key={u}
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

/** Whether functions are declared inline, in the line under a title. */
function Inline({ m, keys }: { m: Model; keys: number[] }) {
  const of = keys.map((k) => m.fnMap.get(k)!).filter((f) => f.inline !== undefined);
  if (of.length === 0) return null;
  const n = of.filter((f) => f.inline).length;
  return (
    <span title="Declared inline, also by being defined in a class or constexpr">
      {" · "}
      {n === of.length ? "inline" : n === 0 ? "not inline" : `${n} inline`}
    </span>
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
        <DefinedIn m={m} file={grp.file} line={single?.line} />
        {grp.isTemplate && grp.keys.length > 0 && <> · {grp.keys.length} instance{grp.keys.length === 1 ? "" : "s"}</>}
        <Inline m={m} keys={grp.keys} />
        </>
      } />
      {tree && (
        <TimeOf
          key={g}
          m={m}
          root={tree}
          facts={<Share m={m} total={grp.total} inSeveral={single ? 0 : grp.inSeveral} units={grp.units} all={grp.allUnits} several={!single} main={tree ? mainPasses(tree) : 0} />}
        />
      )}
    </div>
  );
}

/** What a function or the functions of a group took, as a part of the tree of all time. */
function TimeOf({ m, root, facts }: { m: Model; root: FlameNode; facts: ReactNode }) {
  if (root.children.length === 0) return null;
  return (
    <Section
      title="Front end and optimization"
      aside={<span className="head-value" title="The front end's time in the bodies, and the time of the optimization passes, summed over units">{dur(root.value)}</span>}
    >
      <TimeTree m={m} root={root} facts={facts} />
    </Section>
  );
}

/** How much of the build the optimization of a function or template is, and how often it is done. */
function Share({ m, total, inSeveral, units, all, several, main }: { m: Model; total: number; inSeveral: number; units: PerUnit; all: number; several: boolean; main: number }) {
  // Of one function the tree tells the units.
  return (
    <>
      {several && <Fact value={`${all} of ${m.nUnits}`} label="units" title="Units with it" />}
      {total > 0 && <Fact value={pct(total, m.view.build.compiler_wall_ns)} label="optimizing" title="The time optimizing it, of the wall time of all compiler runs" />}
      {several && total > 0 && <Fact value={dur(Math.max(0, ...units.values()))} label="max per unit" title="The most optimization time in one unit" />}
      {main > 0 && <Fact value={dur(main)} label="all_passes" title="Optimizing it and generating its code, after GCC looked at the whole unit (GCC's list all_passes)" />}
      {inSeveral > 0 && <Fact value={dur(inSeveral)} label="in several units" title="The time of its functions that several units process" />}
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
        <DefinedIn m={m} file={f.file} line={f.line} />
        {(grp.isTemplate || grp.keys.length > 1) && (
          <>
            {" · "}
            {grp.isTemplate ? "instance of" : "one of the functions named"}{" "}
            <a className="mono" href={href.group(grp.group)}>{abbreviate(m.str(grp.group), 60)}</a>
          </>
        )}
        <Inline m={m} keys={[k]} />
        </>
      } />
      {tree && <TimeOf key={k} m={m} root={tree} facts={<Share m={m} total={f.total} inSeveral={0} units={f.units} all={0} several={false} main={mainPasses(tree)} />} />}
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
  return (
    <div className="page">
      <PageHead kind="header" title={m.str(file)} mono />
      <Section
        title="Preprocessing"
        aside={<span className="head-value" title="Reading the file and all it includes, also what was already read, summed over units">{dur(below)}</span>}
      >
        <UnitBars
          m={m}
          values={by.total}
          overlaps
          label="all units"
          total={below}
          partition
          facts={
            <>
              <Fact value={`${by.total.size} of ${m.nUnits}`} label="units" title="Units whose includes lead to it" />
              <Fact value={dur(own)} label="itself" title="Reading the file, without what it includes" />
              <Fact value={dur(below - own)} label="included" title="Reading the files it includes; other headers may include them, too" />
              <Fact value={m.below(file)?.count ?? 0} label="files" title="Files its includes lead to, in any unit" />
              <Fact value={h.bytes != null ? size(h.bytes) : "unknown"} label="size" title="Size of the file" />
              {h.cost && (
                <Fact
                  value={h.cost.standalone_ns != null ? dur(h.cost.standalone_ns) : "failed"}
                  label="alone"
                  title={"Compile time of the header on its own, measured by gnumonic headers" + (h.cost.error ? `: ${h.cost.error}` : "")}
                />
              )}
            </>
          }
        />
      </Section>
      {around ? (
        <Section title="Includes around it">
          <IncludeMap key={file} m={m} graph={around} focus={file} keep={40} />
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
          title="Functions defined here"
          aside={<span className="head-value" title="The front end's time in the bodies of the functions defined in this file, and the time of the optimization passes run on them, summed over units">{dur(functions.value)}</span>}
        >
          <TimeTree
            key={"functions" + file}
            m={m}
            root={functions}
            facts={<Fact value={pct(functions.value, m.view.build.compiler_wall_ns)} label="of compile" title="Of the wall time of all compiler runs" />}
          />
        </Section>
      )}
    </div>
  );
}
