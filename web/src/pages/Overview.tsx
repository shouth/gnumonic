// SPDX-License-Identifier: Apache-2.0
//
// The build at a glance: its wall time with when each compiler ran, and the
// compile time with what it went to.

import { useMemo } from "react";
import { BarTree, useTree } from "../components/BarTree";
import { CompileTree } from "./CompileTree";
import { useNamed } from "./hooks";
import { Includes, Timers } from "./shared";

/** Of all the report's units. */
import { Timeline, type TimelineUnit } from "../components/Timeline";
import { Fact, Section } from "../components/ui";
import { node, withParents, type FlameNode } from "../data/flame";
import { bytes, clampTail, dur, pct, plural } from "../format";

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
  units: number;
  failed_units: number;
  compile_ns: number;
  cpu_ns: number;
  gc_ns: number;
  parse_ns: number;
  optimization_ns: number;
  precompiled: number;
  other_units: number;
  other_ns: number;
  check_units: number;
  check_ns: number;
  unreadable_records: number;
  untimed_bodies: number;
  untimed_ns: number;
  pass_mismatch_units: number;
  overhead_ns: number;
  timevar_units: number;
  unread_timevars: number;
  changed_files: number;
}

interface UnitRow {
  unit: string;
  name: string;
  source: string | null;
  source_name: string | null;
  options: string;
  variant: string | null;
  start_ns: number;
  end_ns: number;
  errors: boolean;
  in_report: boolean;
  preprocess_ns: number;
  parse_ns: number;
  optimization_ns: number;
}

export function Overview({ b }: { b: BuildRow }) {
  const units = useNamed<UnitRow>("units");
  const scoped = b.other_units > 0;
  return (
    <div className="page">
      <Section title="Build" aside={<span className="head-value" title="Wall time of the build command">{dur(b.wall_ns)}</span>}>
        {units ? (
          <Units
            units={units}
            wall={b.wall_ns}
            facts={
              <>
                <Fact
                  value={scoped ? `${b.units} of ${b.units + b.other_units}` : b.units}
                  label="units"
                  title={scoped ? "Units in this report, of all in the build" : "Units"}
                />
                <Fact value={b.average_parallelism.toFixed(1)} label="avg parallel" title="Units at once on average, while any was running" />
                <Fact value={b.max_parallelism} label="max parallel" title="The most units at once" />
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

      <Section title="Compile time" aside={<span className="head-value" title="Wall time of all units, summed">{dur(b.compile_ns)}</span>}>
        <CompileTree facts={<Fact value={dur(b.cpu_ns)} label="CPU" title="User and system time of the units" />} />
      </Section>

      <Includes unit="" title="Includes of the project" />

      <Timers unit="" total={b.compile_ns} />

      <Notes b={b} />
    </div>
  );
}

/** The units on the build's timeline, and their wall times as bars: a source compiled several times as one row. */
function Units({ units, wall, facts }: { units: UnitRow[]; wall: number; facts: React.ReactNode }) {
  // Those of the report first: their numbers select them.
  const ordered = useMemo(() => [...units.filter((r) => r.in_report), ...units.filter((r) => !r.in_report)], [units]);
  const timeline: TimelineUnit[] = useMemo(
    () => ordered.map((r) => ({ name: r.name, start: r.start_ns, end: r.end_ns, inReport: r.in_report, errors: r.errors, link: r.in_report ? `#/units/${r.unit}` : undefined })),
    [ordered],
  );
  const root = useMemo(() => unitsTree(ordered.filter((r) => r.in_report), wall), [ordered, wall]);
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
        units={timeline}
        wall={wall}
        selected={tree.selected === root ? null : unitsIn(tree.selected)}
        onSelect={(u) => tree.select(byIndex.get(u) ?? root, "chart")}
        hovered={tree.hovered && tree.hovered !== root ? unitsIn(tree.hovered) : new Set()}
        onHover={(u) => tree.hover(u !== null ? byIndex.get(u) ?? null : null)}
      />
      <BarTree tree={tree} linkOf={(n) => n.link} partition={false} facts={facts} />
    </div>
  );
}

/** The report's units, a source compiled several times as one row, by the options that tell its units apart. */
function unitsTree(units: UnitRow[], wall: number): FlameNode {
  const unit = (r: UnitRow, i: number) => {
    const n = node(r.name, "unit", r.end_ns - r.start_ns, i);
    n.link = `#/units/${r.unit}`;
    n.parts = [
      { value: r.preprocess_ns, tone: "pre" },
      { value: r.parse_ns, tone: "parse" },
      { value: r.optimization_ns, tone: "optimization" },
      { value: Math.max(0, r.end_ns - r.start_ns - r.preprocess_ns - r.parse_ns - r.optimization_ns), tone: "other" },
    ];
    return n;
  };
  const byValue = (a: FlameNode, b: FlameNode) => b.value - a.value;
  const together = (label: string, kind: "source" | "group", children: FlameNode[], title: string) => {
    const n = node(label, kind, children.reduce((a, c) => a + c.value, 0), undefined, children.sort(byValue));
    n.parts = (["pre", "parse", "optimization", "other"] as const).map((tone, i) => ({ tone, value: children.reduce((a, c) => a + (c.parts?.[i].value ?? 0), 0) }));
    n.summed = true;
    n.title = title;
    return n;
  };
  const bySource = new Map<string, number[]>();
  units.forEach((r, i) => {
    const key = r.source ?? `unit ${r.unit}`;
    bySource.set(key, [...(bySource.get(key) ?? []), i]);
  });
  const rows: FlameNode[] = [];
  for (const all of bySource.values()) {
    if (all.length < 2) {
      rows.push(unit(units[all[0]], all[0]));
      continue;
    }
    const sets = new Map<string, number[]>();
    for (const i of all) sets.set(units[i].options, [...(sets.get(units[i].options) ?? []), i]);
    const options = [...sets.keys()].map((o) => o.split(" "));
    const named = options.some((of) => of.some((o) => !options.every((x) => x.includes(o))));
    const children =
      sets.size === 1
        ? all.map((i) => unit(units[i], i))
        : [...sets.values()].map((list, k) => {
            const own = options[k].filter((o) => !options.every((x) => x.includes(o)));
            const label = own.join(" ") || (named ? "without these options" : "another compiler or order of options");
            const g = together(`${clampTail(label)} · ${plural(list.length, "unit")}`, "group", list.map((i) => unit(units[i], i)), "Units with the same compiler and options, named by the options not all units of the source have; the sum of their wall times");
            if (clampTail(label) !== label) g.name = `${label} · ${plural(list.length, "unit")}`;
            return g;
          });
    const same = sets.size === 1 ? " with the same options" : "";
    rows.push(together(`${units[all[0]].source_name} · ${plural(all.length, "unit")}${same}`, "source", children, "A source compiled several times; the sum of the wall times of its units"));
  }
  rows.sort(byValue);
  return withParents(node("build", "root", wall, undefined, rows));
}

/** What is not in the report, and what makes it less than whole. */
function Notes({ b }: { b: BuildRow }) {
  const out: string[] = [];
  const warn: string[] = [];
  if (b.failed_units > 0) warn.push(`${plural(b.failed_units, "unit")} ended with errors: GCC stopped, so what it measured stops there too.`);
  if (b.unreadable_records > 0) warn.push(`${plural(b.unreadable_records, "record")} could not be read (a compiler crashed or was killed?): those units are not in this report.`);
  if (b.max_parallelism > b.cpus) warn.push(`Up to ${b.max_parallelism} compilers ran at once on ${b.cpus} CPUs: their times include waiting for a CPU.`);
  if (b.untimed_bodies > 0)
    warn.push(`${plural(b.untimed_bodies, "function body")} could not be timed (their start or end was not seen)${b.untimed_ns > 0 ? `; ${dur(b.untimed_ns)} of time is in no body` : ""}.`);
  if (b.pass_mismatch_units > 0) warn.push(`In ${plural(b.pass_mismatch_units, "unit")} gnumonic's marks of passes did not match GCC's: some pass times may be off.`);
  if (b.overhead_ns * 10 > b.compile_ns)
    warn.push(`gnumonic's callbacks took ${dur(b.overhead_ns)} (${pct(b.overhead_ns, b.compile_ns)}) of the units, more than usual: that is apart from the times told, but measuring slows GCC down more than its callbacks take, and that is in them.`);
  if (b.changed_files > 0) warn.push(`${plural(b.changed_files, "file")} of the project changed while the build read them: they are not kept, and what is written on their lines is not shown.`);
  if (b.precompiled > 0) out.push(`With ${plural(b.precompiled, "precompiled header")} from elsewhere that units of this report use.`);
  if (b.other_units > 0) out.push(`Not in this report: ${plural(b.other_units, "unit")}, ${dur(b.other_ns)}. What units at once is told of all of them.`);
  if (b.check_units > 0) out.push(`Configure checks: ${plural(b.check_units, "unit")}, ${dur(b.check_ns)} (not included; gnumonic serve --configure-checks includes them).`);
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
