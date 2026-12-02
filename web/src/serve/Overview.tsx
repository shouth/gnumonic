// SPDX-License-Identifier: Apache-2.0
//
// The build at a glance: its wall time with when each compiler ran, and the
// compile time with what it went to.

import { useEffect, useMemo, useState } from "react";
import { named } from "../db/api";
import { BarTree, useTree } from "../components/BarTree";
import { Table } from "../components/Table";
import { Timeline, type TimelineRun } from "../components/Timeline";
import { Fact, FoldedSection, Section } from "../components/ui";
import { node, withParents, type FlameNode } from "../data/flame";
import { bytes, dur, pct, plural } from "../format";

/** The query "build": the build as a whole. */
export interface BuildRow {
  command: string[];
  project_root: string;
  wall_ns: number;
  finished: boolean;
  exit_code: number | null;
  exit_signal: number | null;
  cpus: number;
  ccache: boolean;
  busy_ns: number;
  max_parallelism: number;
  max_concurrent_rss_bytes: number;
  average_parallelism: number;
  runs: number;
  failed_runs: number;
  compile_ns: number;
  cpu_ns: number;
  gc_ns: number;
  front_ns: number;
  optimization_ns: number;
  precompiled: number;
  other_runs: number;
  other_ns: number;
  check_runs: number;
  check_ns: number;
  unreadable_records: number;
  untimed_bodies: number;
  untimed_ns: number;
  pass_mismatch_runs: number;
  own_ns: number;
  timevar_runs: number;
  unread_timevars: number;
  changed_files: number;
}

interface RunRow {
  run: string;
  name: string;
  source: string | null;
  source_name: string | null;
  options: string;
  variant: string | null;
  start_ns: number;
  end_ns: number;
  errors: boolean;
  in_report: boolean;
  front_ns: number;
  back_ns: number;
}

/** A query's rows once they are there. */
function useNamed<R>(name: string): R[] | null {
  const [rows, setRows] = useState<R[] | null>(null);
  useEffect(() => {
    named<R>(name).then(setRows, () => setRows([]));
  }, [name]);
  return rows;
}

export function Overview({ b }: { b: BuildRow }) {
  const runs = useNamed<RunRow>("runs");
  const phases = useNamed<{ phase: string; ns: number }>("phases");
  const timevars = useNamed<{ name: string; wall_ns: number; ggc_bytes: number }>("timevars");
  const scoped = b.other_runs > 0;
  return (
    <div className="page">
      <Section title="Build" aside={<span className="head-value" title="Wall time of the build command">{dur(b.wall_ns)}</span>}>
        {runs ? (
          <Runs
            runs={runs}
            wall={b.wall_ns}
            facts={
              <>
                <Fact
                  value={scoped ? `${b.runs} of ${b.runs + b.other_runs}` : b.runs}
                  label="runs"
                  title={scoped ? "Compiler runs in this report, of all in the build" : "Compiler runs"}
                />
                <Fact value={b.average_parallelism.toFixed(1)} label="avg parallel" title="Compiler runs at once on average, while any was running" />
                <Fact value={b.max_parallelism} label="max parallel" title="The most compiler runs at once" />
                <Fact value={b.cpus} label="CPUs" />
                <Fact value={pct(b.busy_ns, b.wall_ns)} label="busy" title="The part of the build's wall time while a compiler was running" />
                <Fact value={bytes(b.max_concurrent_rss_bytes)} label="peak memory" title="The largest sum of the peak resident set sizes of compilers running at once" />
              </>
            }
          />
        ) : (
          <div className="splash loading muted">Loading…</div>
        )}
      </Section>

      <Section title="Compile time" aside={<span className="head-value" title="Wall time of all compiler runs, summed">{dur(b.compile_ns)}</span>}>
        {phases ? <Phases phases={phases} total={b.compile_ns} cpu={b.cpu_ns} /> : <div className="splash loading muted">Loading…</div>}
      </Section>

      {timevars && timevars.length > 0 && (
        <FoldedSection title="GCC's own timers">
          <Table
            rows={timevars}
            rowKey={(t) => t.name}
            noun="timers"
            sort="time"
            limit={15}
            search={(t) => t.name}
            columns={[
              { id: "name", label: "Timer", value: (t) => t.name, render: (t) => <span className="mono">{t.name}</span> },
              { id: "time", label: "Wall", num: true, bar: true, tone: "timer", overlaps: true, title: "As GCC reported it with -ftime-report; timers overlap", value: (t) => t.wall_ns, render: (t) => dur(t.wall_ns) },
              { id: "share", label: "Of compile", num: true, value: (t) => t.wall_ns, render: (t) => pct(t.wall_ns, b.compile_ns) },
              { id: "memory", label: "Allocated", num: true, title: "What GCC allocated in its collected heap (GGC) under it", value: (t) => t.ggc_bytes, render: (t) => (t.ggc_bytes ? bytes(t.ggc_bytes) : "–") },
            ]}
          />
        </FoldedSection>
      )}

      <Notes b={b} />
    </div>
  );
}

/** The runs on the build's timeline, and their wall times as bars: a source compiled several times as one row. */
function Runs({ runs, wall, facts }: { runs: RunRow[]; wall: number; facts: React.ReactNode }) {
  // Those of the report first: their numbers select them.
  const ordered = useMemo(() => [...runs.filter((r) => r.in_report), ...runs.filter((r) => !r.in_report)], [runs]);
  const timeline: TimelineRun[] = useMemo(
    () => ordered.map((r) => ({ name: r.name, start: r.start_ns, end: r.end_ns, inReport: r.in_report, errors: r.errors })),
    [ordered],
  );
  const root = useMemo(() => runsTree(ordered.filter((r) => r.in_report), wall), [ordered, wall]);
  const byIndex = useMemo(() => {
    const leaves = new Map<number, FlameNode>();
    const walk = (n: FlameNode) => (n.kind === "unit" ? leaves.set(n.ref as number, n) : n.children.forEach(walk));
    walk(root);
    return leaves;
  }, [root]);
  const tree = useTree(root);
  const unitsIn = (n: FlameNode): Set<number> => (n.kind === "unit" ? new Set([n.ref as number]) : new Set(n.children.flatMap((c) => [...unitsIn(c)])));
  return (
    <div className="time-tree">
      <Timeline
        runs={timeline}
        wall={wall}
        selected={tree.selected === root ? null : unitsIn(tree.selected)}
        onSelect={(u) => tree.select(byIndex.get(u) ?? root, "chart")}
        hovered={tree.hovered && tree.hovered !== root ? unitsIn(tree.hovered) : new Set()}
        onHover={(u) => tree.hover(u !== null ? byIndex.get(u) ?? null : null)}
      />
      <BarTree tree={tree} linkOf={() => undefined} partition={false} facts={facts} />
    </div>
  );
}

/** The report's runs, a source compiled several times as one row, by the options that tell its runs apart. */
function runsTree(runs: RunRow[], wall: number): FlameNode {
  const run = (r: RunRow, i: number) => {
    const n = node(r.name, "unit", r.end_ns - r.start_ns, i);
    n.parts = [
      { value: r.front_ns, tone: "front" },
      { value: r.back_ns, tone: "back" },
      { value: Math.max(0, r.end_ns - r.start_ns - r.front_ns - r.back_ns), tone: "other" },
    ];
    return n;
  };
  const byValue = (a: FlameNode, b: FlameNode) => b.value - a.value;
  const together = (label: string, kind: "source" | "group", children: FlameNode[], title: string) => {
    const n = node(label, kind, children.reduce((a, c) => a + c.value, 0), undefined, children.sort(byValue));
    n.parts = (["front", "back", "other"] as const).map((tone, i) => ({ tone, value: children.reduce((a, c) => a + (c.parts?.[i].value ?? 0), 0) }));
    n.summed = true;
    n.title = title;
    return n;
  };
  const bySource = new Map<string, number[]>();
  runs.forEach((r, i) => {
    const key = r.source ?? `run ${r.run}`;
    bySource.set(key, [...(bySource.get(key) ?? []), i]);
  });
  const rows: FlameNode[] = [];
  for (const all of bySource.values()) {
    if (all.length < 2) {
      rows.push(run(runs[all[0]], all[0]));
      continue;
    }
    const sets = new Map<string, number[]>();
    for (const i of all) sets.set(runs[i].options, [...(sets.get(runs[i].options) ?? []), i]);
    const options = [...sets.keys()].map((o) => o.split(" "));
    const named = options.some((of) => of.some((o) => !options.every((x) => x.includes(o))));
    const children =
      sets.size === 1
        ? all.map((i) => run(runs[i], i))
        : [...sets.values()].map((list, k) => {
            const own = options[k].filter((o) => !options.every((x) => x.includes(o)));
            const label = own.join(" ") || (named ? "without these options" : "another compiler or order of options");
            return together(`${label} · ${plural(list.length, "run")}`, "group", list.map((i) => run(runs[i], i)), "Runs with the same compiler and options, named by the options not all runs of the source have; the sum of their wall times");
          });
    const same = sets.size === 1 ? " with the same options" : "";
    rows.push(together(`${runs[all[0]].source_name} · ${plural(all.length, "run")}${same}`, "source", children, "A source compiled several times; the sum of the wall times of its runs"));
  }
  rows.sort(byValue);
  return withParents(node("build", "root", wall, undefined, rows));
}

const PHASES: Record<string, string> = {
  setup: "compiler start-up",
  frontend: "preprocessing, parsing, template instantiation",
  lowering: "gimplification and lowering",
  ipa: "early optimizations, interprocedural analysis",
  late_ipa: "late interprocedural passes",
  optimize_codegen: "optimization and code generation per function",
  output: "assembly and debug info output",
  finish: "shutdown",
};

/** The compile time by phase. */
function Phases({ phases, total, cpu }: { phases: { phase: string; ns: number }[]; total: number; cpu: number }) {
  const root = useMemo(() => {
    const children = phases.map((p) => {
      const n = node(p.phase, "phase", p.ns, p.phase);
      n.gloss = PHASES[p.phase];
      return n;
    });
    const root = node("all units", "root", total, undefined, children);
    root.inOrder = true;
    return withParents(root);
  }, [phases, total]);
  const tree = useTree(root);
  return <BarTree tree={tree} linkOf={() => undefined} facts={<Fact value={dur(cpu)} label="CPU" title="User and system time of the compiler runs" />} />;
}

/** What is not in the report, and what makes it less than whole. */
function Notes({ b }: { b: BuildRow }) {
  const out: string[] = [];
  const warn: string[] = [];
  if (b.failed_runs > 0) warn.push(`${plural(b.failed_runs, "compiler run")} ended with errors: GCC stopped, so what it measured stops there too.`);
  if (b.unreadable_records > 0) warn.push(`${plural(b.unreadable_records, "record")} could not be read (a compiler crashed or was killed?): those runs are not in this report.`);
  if (b.max_parallelism > b.cpus) warn.push(`Up to ${b.max_parallelism} compilers ran at once on ${b.cpus} CPUs: their times include waiting for a CPU.`);
  if (b.untimed_bodies > 0)
    warn.push(`${plural(b.untimed_bodies, "function body")} could not be timed (their start or end was not seen)${b.untimed_ns > 0 ? `; ${dur(b.untimed_ns)} of time is in no body` : ""}.`);
  if (b.pass_mismatch_runs > 0) warn.push(`In ${plural(b.pass_mismatch_runs, "unit")} gnumonic's marks of passes did not match GCC's: some pass times may be off.`);
  if (b.own_ns * 10 > b.compile_ns)
    warn.push(`gnumonic's callbacks took ${dur(b.own_ns)} (${pct(b.own_ns, b.compile_ns)}) of the compiler runs, more than usual: that is apart from the times told, but measuring slows GCC down more than its callbacks take, and that is in them.`);
  if (b.changed_files > 0) warn.push(`${plural(b.changed_files, "file")} of the project changed while the build read them: they are not kept, and what is written on their lines is not shown.`);
  if (b.precompiled > 0) out.push(`With ${plural(b.precompiled, "precompiled header")} from elsewhere that units of this report use.`);
  if (b.other_runs > 0) out.push(`Not in this report: ${plural(b.other_runs, "compiler run")}, ${dur(b.other_ns)}. What runs at once is told of all of them.`);
  if (b.check_runs > 0) out.push(`Configure checks: ${plural(b.check_runs, "run")}, ${dur(b.check_ns)} (not included; gnumonic serve --configure-checks includes them).`);
  if (b.ccache) out.push("ccache is in use: units served from its cache were not compiled and are not included.");
  if (b.unread_timevars > 0) out.push(`GCC's timers of ${plural(b.unread_timevars, "unit")} could not be read: an unknown format.`);
  if (out.length + warn.length === 0) return null;
  return (
    <div className="notes">
      {warn.map((w, i) => (
        <p className="note warn" key={`w${i}`}>{w}</p>
      ))}
      {out.map((o, i) => (
        <p className="note" key={`n${i}`}>{o}</p>
      ))}
    </div>
  );
}
