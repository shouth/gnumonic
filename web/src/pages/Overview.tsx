// SPDX-License-Identifier: Apache-2.0
//
// The build at a glance: its wall time with when each compiler ran, and the
// compile time with what it went to.

import type { Model } from "../data/model";
import type { Build } from "../data/types";
import type { OnDemand } from "../data/types";
import { useParts } from "../components/hooks";
import { bytes, dur, pct, plural } from "../format";
import { UnitBars } from "../components/UnitBars";
import { Fact, Section } from "../components/ui";
import { TimeTree } from "../components/TimeTree";
import { buildIncludeMap, mapFiles } from "../data/includeMap";
import { buildTree, repeatedRuns, runsTree } from "../data/flame";
import { IncludeMap } from "../components/IncludeMap";
import { Timevars } from "../components/Timevars";
import { useMemo } from "react";

/** What the tree of compile time needs that is a part of its own: the front end of all units. */
const TREE_PARTS: (keyof OnDemand)[] = ["front-end"];

export function Overview({ m }: { m: Model }) {
  const b = m.view.build;
  // The rest of the page does not wait for it.
  const treeReady = useParts(m, TREE_PARTS);
  const tree = useMemo(() => (treeReady ? buildTree(m) : null), [m, treeReady]);
  const graph = useMemo(() => {
    return buildIncludeMap(m);
  }, [m]);
  const runs = useMemo(() => runsTree(m), [m]);
  const again = useMemo(() => repeatedRuns(m), [m]);
  const write = m.view.units.write_ns.reduce((a, x) => a + x, 0);
  const walls = useMemo(() => new Map(m.units.map((u) => [u, m.wall(u)])), [m]);
  const health = healthNotes(b);
  return (
    <div className="page">
      <Section
        title="Build"
        aside={<span className="head-value" title="Wall time of the build command">{dur(b.wall_ns)}</span>}
      >
        <UnitBars
          m={m}
          values={walls}
          label="build"
          total={b.wall_ns}
          measure="wall"
          partition={false}
          rows={runs}
          facts={
            <>
              <Fact
                value={b.scope ? `${b.compiler_runs} of ${b.compiler_runs + b.others.runs}` : b.compiler_runs}
                label="runs"
                title={b.scope ? "Compiler runs in this report, of all in the build" : "Compiler runs"}
              />
              <Fact value={b.average_parallelism.toFixed(1)} label="avg parallel" title="Compiler runs at once on average, while any was running" />
              <Fact value={b.max_parallelism} label="max parallel" title="The most compiler runs at once" />
              <Fact value={b.cpus} label="CPUs" />
              <Fact value={pct(b.compiler_busy_ns, b.wall_ns)} label="busy" title="The part of the build's wall time while a compiler was running" />
              <Fact value={bytes(b.max_concurrent_rss_bytes)} label="peak memory" title="The largest sum of the peak resident set sizes of compilers running at once" />
              {again > 0 && <Fact value={again} label="repeated runs" title="Runs with a source and options already compiled" />}
            </>
          }
        />
      </Section>

      <Section
        title="Compile time"
        aside={<span className="head-value" title="Wall time of all compiler runs, summed">{dur(b.compiler_wall_ns)}</span>}
      >
        {tree ? <TimeTree
          m={m}
          root={tree}
          facts={
            <>
              <Fact value={dur(b.compiler_cpu_ns)} label="CPU" title="User and system time of the compiler runs" />
              {write > 0 && <Fact value={dur(write)} label="writing records" title="What gnumonic took to write its records after the compiler runs; not part of the tree" />}
            </>
          }
        /> : <div className="splash loading muted">Loading…</div>}
      </Section>

      {graph && (
        <Section
          title="Includes of the project"
        >
          <IncludeMap m={mapFiles(m)} graph={graph} />
        </Section>
      )}

      <Timevars m={m} unit={null} />

      {(b.precompiled > 0 || b.others.runs > 0 || b.checks.runs > 0 || b.ccache || b.unread_timevars > 0 || b.unmeasured.length > 0 || health.length > 0) && (
        <div className="notes">
          {health.map((h, i) => (
            <p className="note warn" key={`h${i}`}>{h}</p>
          ))}
          {b.precompiled > 0 && <p className="note">With {plural(b.precompiled, "precompiled header")} from elsewhere that units of this report use.</p>}
          {b.others.runs > 0 && (
            <p className="note">
              Not in this report: {plural(b.others.runs, "compiler run")}, {dur(b.others.wall_ns)}. What runs at once is told of all of them.
            </p>
          )}
          {b.checks.runs > 0 && (
            <p className="note">
              Configure checks: {plural(b.checks.runs, "run")}, {dur(b.checks.wall_ns)} (not included{b.scope ? "" : "; gnumonic report --html --configure-checks includes them"}).
            </p>
          )}
          {b.ccache && <p className="note">ccache is in use: units served from its cache were not compiled and are not included.</p>}
          {b.unread_timevars > 0 && <p className="note">GCC's timers of {plural(b.unread_timevars, "unit")} could not be read: an unknown format.</p>}
          {b.unmeasured.map((u, i) => (
            <p className="note" key={i}>
              Not measured: GCC {u.version} ({u.target}): {u.reason}
            </p>
          ))}
        </div>
      )}
    </div>
  );
}

/** What makes the measurements less than whole, as notes. */
function healthNotes(b: Build): string[] {
  const h = b.health;
  const out: string[] = [];
  if (b.failed_runs > 0) out.push(`${plural(b.failed_runs, "compiler run")} ended with errors: GCC stopped, so what it measured stops there too.`);
  if (b.unreadable_records > 0) out.push(`${plural(b.unreadable_records, "record")} could not be read (a compiler crashed or was killed?): those runs are not in this report.`);
  if (b.max_parallelism > b.cpus) out.push(`Up to ${b.max_parallelism} compilers ran at once on ${b.cpus} CPUs: their times include waiting for a CPU.`);
  if (h.untimed_bodies > 0)
    out.push(`${plural(h.untimed_bodies, "function body")} could not be timed (their start or end was not seen)${h.untimed_ns > 0 ? `; ${dur(h.untimed_ns)} of time is in no body` : ""}.`);
  if (h.pass_mismatch_units > 0) out.push(`In ${plural(h.pass_mismatch_units, "unit")} gnumonic's marks of passes did not match GCC's: some pass times may be off.`);
  if (h.own_ns * 10 > b.compiler_wall_ns)
    out.push(
      `gnumonic's callbacks took ${dur(h.own_ns)} (${pct(h.own_ns, b.compiler_wall_ns)}) of the compiler runs, more than usual: that is apart from the times told, ` +
        "but measuring slows GCC down more than its callbacks take, and that is in them.",
    );
  if (h.changed_files.length > 0) {
    const more = h.changed_files.length - 3;
    out.push(`${plural(h.changed_files.length, "file")} of the project changed while the build read them (${h.changed_files.slice(0, 3).join(", ")}${more > 0 ? ` and ${more} more` : ""}): they are not kept, and what is written on their lines is not shown.`);
  }
  return out;
}
