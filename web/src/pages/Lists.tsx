// SPDX-License-Identifier: Apache-2.0
//
// Every item of a kind, in one table.

import type { GroupEntry, HeaderEntry, Model, PassEntry, TimevarEntry } from "../data/model";
import { abbreviate, basename, bytes, dur, pct, size } from "../format";
import { href } from "../route";
import { Table } from "../components/Table";
import { PageHead, Phases, Section } from "../components/ui";

export function UnitName({ m, u }: { m: Model; u: number }) {
  return (
    <span className="mono" title={m.unitName(u)}>
      {m.unitName(u)}
      {m.view.units.errors[u] && <span className="err"> (errors)</span>}
    </span>
  );
}

export function GroupName({ m, g }: { m: Model; g: GroupEntry }) {
  return (
    <span className="mono" title={m.str(g.group)}>
      {g.isTemplate && <span className="tag" title="Template: its instances are grouped">template</span>}
      {abbreviate(m.str(g.group))}
    </span>
  );
}

export function UnitsPage({ m }: { m: Model }) {
  const U = m.view.units;
  const b = m.view.build;
  return (
    <div className="page">
      <PageHead title="Units" />
      <p className="lead">Each compiler run of the build: one source file compiled once.</p>
      <Table<number>
        rows={m.units}
        rowKey={(u) => u}
        href={href.unit}
        noun="units"
        sort="wall"
        search={(u) => m.unitName(u)}
        columns={[
          { id: "name", label: "Unit", value: (u) => m.unitName(u), render: (u) => <UnitName m={m} u={u} /> },
          { id: "wall", label: "Wall", num: true, title: "From the start to the end of the compiler run", value: (u) => m.wall(u), render: (u) => dur(m.wall(u)) },
          {
            id: "share", label: "Share of build", num: true, width: "120px",
            title: "The build's wall time divided among the compilers running at each instant",
            value: (u) => U.share_ns[u], render: (u) => pct(U.share_ns[u], b.wall_ns),
          },
          { id: "cpu", label: "CPU", num: true, title: "User and system time", value: (u) => U.cpu_ns[u], render: (u) => dur(U.cpu_ns[u]) },
          { id: "rss", label: "Peak memory", num: true, width: "130px", title: "Peak RSS", value: (u) => U.peak_rss_bytes[u], render: (u) => bytes(U.peak_rss_bytes[u]) },
        ]}
      />
    </div>
  );
}

export function FunctionsPage({ m }: { m: Model }) {
  return (
    <div className="page">
      <PageHead title="Functions and templates" />
      <p className="lead">
        Time GCC spent optimizing each function, summed over units. A template groups its instances. When several units optimize the same
        function, the time beyond doing it once is shown as repeated.
      </p>
      <Table<GroupEntry>
        rows={m.groups}
        rowKey={(g) => g.group}
        href={(g) => href.group(g.group)}
        noun="functions and templates"
        sort="time"
        search={(g) => m.str(g.group)}
        columns={[
          { id: "name", label: "Function or template", value: (g) => m.str(g.group), render: (g) => <GroupName m={m} g={g} /> },
          { id: "time", label: "Optimization", num: true, width: "130px", title: "Optimization time, summed over units", value: (g) => g.total, render: (g) => dur(g.total) },
          { id: "rep", label: "Repeated", num: true, title: "Time beyond optimizing each function once", value: (g) => g.repeated, render: (g) => (g.repeated ? dur(g.repeated) : "–") },
          { id: "units", label: "Units", num: true, width: "70px", value: (g) => g.units.size },
          { id: "file", label: "Defined in", width: "minmax(0, 0.3fr)", value: (g) => m.str(g.file), render: (g) => <span className="muted" title={m.str(g.file)}>{basename(m.str(g.file))}</span> },
        ]}
      />
    </div>
  );
}

export function HeadersPage({ m }: { m: Model }) {
  const measured = m.view.include_costs.length > 0;
  return (
    <div className="page">
      <PageHead title="Headers" />
      <p className="lead">
        Headers the project includes directly, with the time spent preprocessing them (including the headers they include), summed over
        the units including them.
      </p>
      <Table<HeaderEntry>
        rows={m.headers}
        rowKey={(h) => h.file}
        href={(h) => href.header(h.file)}
        noun="headers"
        sort="pre"
        search={(h) => m.str(h.file)}
        columns={[
          { id: "name", label: "Header", value: (h) => m.str(h.file), render: (h) => <span className="mono" title={m.str(h.file)}>{m.str(h.file)}</span> },
          { id: "pre", label: "Preprocessing", num: true, width: "120px", title: "Including nested headers, summed over units", value: (h) => h.preprocess, render: (h) => dur(h.preprocess) },
          { id: "units", label: "Units", num: true, width: "70px", title: "Units including it", value: (h) => h.units.size },
          ...(measured
            ? [{
                id: "alone", label: "Alone", num: true, title: "Compile time of the header on its own (gnumonic headers)",
                value: (h: HeaderEntry) => h.cost?.standalone_ns ?? 0,
                render: (h: HeaderEntry) => (h.cost?.standalone_ns != null ? dur(h.cost.standalone_ns) : ""),
              }]
            : []),
          { id: "size", label: "Size", num: true, width: "80px", value: (h) => h.bytes ?? 0, render: (h) => (h.bytes != null ? size(h.bytes) : "") },
        ]}
      />
    </div>
  );
}

export function CompilerPage({ m }: { m: Model }) {
  const b = m.view.build;
  return (
    <div className="page">
      <PageHead title="Compiler" />
      <p className="lead">Where GCC spent its time, summed over all units.</p>
      <Section title="Phases" note={`Share of compile time (${dur(b.compiler_wall_ns)})`}>
        <Phases names={m.view.phases} values={m.phases.map((p) => p.total)} total={b.compiler_wall_ns} totalLabel="compile time" />
      </Section>
      <Section title="Optimization passes" note="Self time of each pass">
        <Table<PassEntry>
          rows={m.passes}
          rowKey={(p) => p.id}
          noun="passes"
          sort="time"
          limit={15}
          search={(p) => m.str(p.name)}
          columns={[
            { id: "name", label: "Pass", value: (p) => m.str(p.name), render: (p) => <span className="mono">{m.str(p.name)}</span> },
            { id: "kind", label: "Type", width: "100px", value: (p) => m.str(p.kind), render: (p) => <span className="muted">{m.str(p.kind)}</span> },
            { id: "time", label: "Self time", num: true, value: (p) => p.self, render: (p) => dur(p.self) },
            { id: "share", label: "Of compile", num: true, value: (p) => p.self, render: (p) => pct(p.self, b.compiler_wall_ns) },
            { id: "count", label: "Runs", num: true, title: "Times the pass ran", value: (p) => p.count },
          ]}
        />
      </Section>
      {m.timevars.length > 0 && (
        <Section title="GCC timevars" note={`Reported by GCC in ${m.timevarUnits} of ${m.nUnits} units; categories overlap`}>
          <Table<TimevarEntry>
            rows={m.timevars}
            rowKey={(t) => t.name}
            noun="timevars"
            sort="time"
            limit={15}
            search={(t) => t.name}
            columns={[
              { id: "name", label: "Timevar", value: (t) => t.name, render: (t) => <span className="mono">{t.name.replace(/^\|/, "")}</span> },
              { id: "time", label: "Wall", num: true, value: (t) => t.wall, render: (t) => dur(t.wall) },
              { id: "share", label: "Of compile", num: true, value: (t) => t.wall, render: (t) => pct(t.wall, b.compiler_wall_ns) },
              { id: "units", label: "Units", num: true, width: "70px", value: (t) => t.units.size },
            ]}
          />
        </Section>
      )}
    </div>
  );
}
