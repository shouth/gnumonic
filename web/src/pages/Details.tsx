// SPDX-License-Identifier: Apache-2.0
//
// One unit, one function or template, one header.

import { useMemo, useState } from "react";
import { rowsOf, type FnEntry, type GroupEntry, type Model, type PerUnit } from "../data/model";
import { abbreviate, basename, bytes, dur, pct, size } from "../format";
import { href } from "../route";
import { Table } from "../components/Table";
import { Timeline } from "../components/Timeline";
import { PageHead, Phases, Section, Stats } from "../components/ui";
import { GroupName, UnitName } from "./Lists";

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

/** The units something accounts time in: where they ran, and how much. */
function UnitsInvolved({ m, units, label, title }: { m: Model; units: PerUnit; label: string; title: string }) {
  const rows = useMemo(() => [...units.entries()], [units]);
  return (
    <>
      <Timeline m={m} highlight={{ units, label }} lane={8} />
      <Table<[number, number]>
        rows={rows}
        rowKey={(e) => e[0]}
        href={(e) => href.unit(e[0])}
        noun="units"
        sort="v"
        limit={10}
        search={(e) => m.unitName(e[0])}
        columns={[
          { id: "name", label: "Unit", value: (e) => m.unitName(e[0]), render: (e) => <UnitName m={m} u={e[0]} /> },
          { id: "v", label: label[0].toUpperCase() + label.slice(1), num: true, width: "130px", title, value: (e) => e[1], render: (e) => dur(e[1]) },
          { id: "wall", label: "Of unit's wall", num: true, width: "120px", value: (e) => e[1] / Math.max(m.wall(e[0]), 1), render: (e) => pct(e[1], m.wall(e[0])) },
        ]}
      />
    </>
  );
}

export function UnitPage({ m, u }: { m: Model; u: number }) {
  if (!(u < m.nUnits)) return <NotFound />;
  const V = m.view;
  const U = V.units;
  const wall = m.wall(u);
  const F = V.functions;
  const fnRows = rowsOf(m.fnRows, u);
  const self = new Map([[u, wall]]);
  return (
    <div className="page">
      <PageHead crumbs={[{ label: "Units", href: href.units }]} kind="unit" title={m.unitName(u)} mono />
      {U.errors[u] && <p className="err">The compiler reported errors.</p>}
      <Stats
        items={[
          { label: "Wall", value: dur(wall), note: `${pct(wall, V.build.wall_ns)} of the build's wall time`, title: "From the start to the end of the compiler run" },
          { label: "Share of build", value: dur(U.share_ns[u]), note: "wall time divided among the compilers running at once" },
          { label: "CPU", value: dur(U.cpu_ns[u]), note: "user and system" },
          { label: "Peak memory", value: bytes(U.peak_rss_bytes[u]), note: "RSS" },
        ]}
      />
      <Section title="When it ran" note={<>From {dur(U.start_ns[u])} to {dur(U.end_ns[u])} after the build started.</>}>
        <Timeline m={m} highlight={{ units: self, label: "wall" }} lane={8} />
      </Section>
      <Section title="Phases" note="Share of the unit's wall time">
        <Phases names={V.phases} values={V.phases.map((_, i) => U.phases[i][u])} total={wall} totalLabel="the unit's wall time" />
      </Section>
      <Section title="Functions optimized" note="Optimization time in this unit. Also in: how many units optimize the same function.">
        <Table<number>
          rows={fnRows}
          rowKey={(i) => i}
          href={(i) => href.fn(F.group[i], F.key[i])}
          noun="functions"
          sort="time"
          limit={10}
          search={(i) => m.str(F.name[i])}
          columns={[
            { id: "name", label: "Function", value: (i) => m.str(F.name[i]), render: (i) => <span className="mono" title={m.str(F.name[i])}>{m.str(F.name[i])}</span> },
            { id: "time", label: "Optimization", num: true, width: "130px", value: (i) => F.passes_ns[i], render: (i) => dur(F.passes_ns[i]) },
            { id: "units", label: "Also in", num: true, width: "100px", title: "Units optimizing the same function", value: (i) => m.fnMap.get(F.key[i])!.units.size, render: (i) => { const n = m.fnMap.get(F.key[i])!.units.size; return n > 1 ? `${n} units` : "–"; } },
          ]}
        />
      </Section>
      <Section title="Includes" note="Preprocessing time of each header, including the headers it includes">
        <IncludeTree m={m} u={u} />
      </Section>
      <Section title="Compiler command">
        <details>
          <summary className="muted">Show</summary>
          <pre className="cmd mono">{U.argv[u].map(m.str).join(" ")}</pre>
        </details>
      </Section>
    </div>
  );
}

function IncludeTree({ m, u }: { m: Model; u: number }) {
  const I = m.view.includes;
  const nodes = useMemo(() => rowsOf(m.includeRows, u), [m, u]);
  const children = useMemo(() => {
    const c = new Map<number, number[]>();
    nodes.forEach((i, n) => {
      const list = c.get(I.parent[i]);
      if (list) list.push(n);
      else c.set(I.parent[i], [n]);
    });
    for (const list of c.values()) list.sort((a, b) => I.preprocess_ns[nodes[b]] - I.preprocess_ns[nodes[a]]);
    return c;
  }, [nodes]);
  if (!nodes.length) return <p className="note">No include data.</p>;
  return (
    <ul className="tree root">
      {(children.get(-1) ?? []).map((n) => (
        <TreeNode key={n} n={n} nodes={nodes} children={children} m={m} />
      ))}
    </ul>
  );
}

function TreeNode({ n, nodes, children, m }: { n: number; nodes: number[]; children: Map<number, number[]>; m: Model }) {
  const I = m.view.includes;
  const i = nodes[n];
  const kids = children.get(n) ?? [];
  const [open, setOpen] = useState(false);
  const file = I.file[i];
  return (
    <li>
      <div className="tree-row">
        <button className={"twisty" + (kids.length ? "" : " leaf")} onClick={() => setOpen(!open)} disabled={!kids.length} aria-label={open ? "Collapse" : "Expand"}>
          {kids.length ? (open ? "▾" : "▸") : ""}
        </button>
        <span className="tree-ns">{dur(I.preprocess_ns[i])}</span>
        {m.headerMap.has(file) ? (
          <a className="mono" href={href.header(file)}>{m.str(file)}</a>
        ) : (
          <span className="mono">{m.str(file)}</span>
        )}
        {kids.length > 0 && <span className="muted small">{kids.length} included</span>}
      </div>
      {open && (
        <ul className="tree">
          {kids.map((k) => (
            <TreeNode key={k} n={k} nodes={nodes} children={children} m={m} />
          ))}
        </ul>
      )}
    </li>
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
      <PageHead crumbs={[{ label: "Functions and templates", href: href.functions }]} kind={grp.isTemplate ? "template" : "function"} title={m.str(grp.group)} mono />
      <p className="lead">
        Defined in <DefinedIn m={m} file={grp.file} line={single?.line} />
        {grp.isTemplate && <>. Template arguments are collapsed: its {grp.keys.length} instances are grouped.</>}
      </p>
      <OptimizationStats m={m} total={grp.total} repeated={grp.repeated} units={grp.units.size} instances={grp.isTemplate || grp.keys.length > 1 ? grp.keys.length : undefined} />
      <Section title="Units optimizing it" note="Highlighted on the build's timeline; time spent optimizing it in each">
        <UnitsInvolved m={m} units={grp.units} label="optimization" title="Optimization time in the unit" />
      </Section>
      {!single && <Instances m={m} grp={grp} />}
    </div>
  );
}

function OptimizationStats({ m, total, repeated, units, instances }: { m: Model; total: number; repeated: number; units: number; instances?: number }) {
  return (
    <Stats
      items={[
        { label: "Optimization", value: dur(total), note: `summed over units, ${pct(total, m.view.build.compiler_wall_ns)} of compile time` },
        { label: "Repeated", value: repeated ? dur(repeated) : "–", note: repeated ? `${pct(repeated, total)} of it, beyond optimizing each function once` : "optimized in one unit only", title: "Time beyond optimizing each function once" },
        { label: "Units", value: String(units), note: `of ${m.nUnits}` },
        ...(instances !== undefined ? [{ label: "Instances", value: String(instances), note: "distinct functions" }] : []),
      ]}
    />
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
          { id: "time", label: "Optimization", num: true, width: "130px", value: (f) => f.total, render: (f) => dur(f.total) },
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
      <PageHead
        crumbs={[
          { label: "Functions and templates", href: href.functions },
          { label: abbreviate(m.str(grp.group), 50), href: href.group(grp.group) },
        ]}
        kind="function"
        title={m.str(f.name)}
        mono
      />
      <p className="lead">
        Defined at <DefinedIn m={m} file={f.file} line={f.line} />
      </p>
      <OptimizationStats m={m} total={f.total} repeated={f.repeated} units={f.units.size} />
      <Section title="Units optimizing it" note="Highlighted on the build's timeline; time spent optimizing it in each">
        <UnitsInvolved m={m} units={f.units} label="optimization" title="Optimization time in the unit" />
      </Section>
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
  if (!h) return <NotFound />;
  const defined = m.groupsByFile.get(file) ?? [];
  return (
    <div className="page">
      <PageHead crumbs={[{ label: "Headers", href: href.headers }]} kind="header" title={m.str(file)} mono />
      <Stats
        items={[
          { label: "Preprocessing", value: dur(h.preprocess), note: "including nested headers, summed over units" },
          { label: "Units including it", value: String(h.units.size), note: `of ${m.nUnits}` },
          ...(h.cost ? [{ label: "Compiled alone", value: h.cost.standalone_ns != null ? dur(h.cost.standalone_ns) : "–", note: h.cost.error ?? "measured by gnumonic headers" }] : []),
          { label: "Size", value: h.bytes != null ? size(h.bytes) : "–", note: "the file alone" },
        ]}
      />
      <Section title="Units including it" note="Highlighted on the build's timeline; preprocessing time of this header in each">
        <UnitsInvolved m={m} units={h.units} label="preprocessing" title="Preprocessing time, including nested headers" />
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
      {defined.length > 0 && (
        <Section title="Functions and templates defined here" note={`Optimization time, summed over units: ${dur(h.defines)} in total`}>
          <Table<GroupEntry>
            rows={defined}
            rowKey={(g) => g.group}
            href={(g) => href.group(g.group)}
            noun="functions and templates"
            sort="time"
            limit={10}
            search={(g) => m.str(g.group)}
            columns={[
              { id: "name", label: "Function or template", value: (g) => m.str(g.group), render: (g) => <GroupName m={m} g={g} /> },
              { id: "time", label: "Optimization", num: true, width: "130px", value: (g) => g.total, render: (g) => dur(g.total) },
              { id: "units", label: "Units", num: true, width: "70px", value: (g) => g.units.size },
            ]}
          />
        </Section>
      )}
    </div>
  );
}
