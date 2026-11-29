// SPDX-License-Identifier: Apache-2.0
//
// The build at a glance: its wall time with when each compiler ran, and the
// compile time with what it went to.

import type { Model } from "../data/model";
import type { OnDemand } from "../data/types";
import { useParts } from "../components/hooks";
import { bytes, dur, pct, plural } from "../format";
import { UnitBars } from "../components/UnitBars";
import { Fact, Section } from "../components/ui";
import { TimeTree } from "../components/TimeTree";
import { buildIncludeMap } from "../data/includeMap";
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
          <IncludeMap m={m} graph={graph} />
        </Section>
      )}

      <Timevars m={m} unit={null} />

      {(b.precompiled > 0 || b.others.runs > 0 || b.checks.runs > 0 || b.ccache || b.unread_timevars > 0 || b.unmeasured.length > 0) && (
        <div className="notes">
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
