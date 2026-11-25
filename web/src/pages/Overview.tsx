// SPDX-License-Identifier: Apache-2.0
//
// The build at a glance: its wall time with when each compiler ran, and the
// compile time with what it went to.

import type { Model } from "../data/model";
import { bytes, dur, pct, plural } from "../format";
import { UnitBars } from "../components/UnitBars";
import { Fact, Section } from "../components/ui";
import { TimeTree } from "../components/TimeTree";
import { buildIncludeMap } from "../data/includeMap";
import { buildTree, repeatedRuns, runsTree } from "../data/flame";
import { IncludeMap } from "../components/IncludeMap";
import { Timevars } from "../components/Timevars";
import { useMemo } from "react";

export function Overview({ m }: { m: Model }) {
  const b = m.view.build;
  const tree = useMemo(() => buildTree(m), [m]);
  const graph = useMemo(() => buildIncludeMap(m), [m]);
  const runs = useMemo(() => runsTree(m), [m]);
  const again = useMemo(() => repeatedRuns(m), [m]);
  const write = m.view.units.write_ns.reduce((a, x) => a + x, 0);
  const walls = useMemo(() => new Map(m.units.map((u) => [u, m.wall(u)])), [m]);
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
              <Fact value={b.compiler_runs} label="runs" title="Compiler runs" />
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
        <TimeTree
          m={m}
          root={tree}
          facts={
            <>
              <Fact value={dur(b.compiler_cpu_ns)} label="CPU" title="User and system time of the compiler runs" />
              {write > 0 && <Fact value={dur(write)} label="writing records" title="What gnumonic took to write its records after the compiler runs; not part of the tree" />}
            </>
          }
        />
      </Section>

      {graph && (
        <Section
          title="Includes of the project"
        >
          <IncludeMap m={m} graph={graph} />
        </Section>
      )}

      <Timevars m={m} unit={null} />

      {(b.left_out.runs > 0 || b.ccache || b.unread_timevars > 0 || b.unmeasured.length > 0) && (
        <div className="notes">
          {b.left_out.runs > 0 && (
            <p className="note">
              Configure checks: {plural(b.left_out.runs, "run")}, {dur(b.left_out.wall_ns)} (not included; gnumonic report --html --configure-checks includes them).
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
