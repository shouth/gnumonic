// SPDX-License-Identifier: Apache-2.0
//
// The build at a glance: its wall time with when each compiler ran, and the
// compile time with what it went to.

import type { Model } from "../data/model";
import { basename, dur, pct } from "../format";
import { href } from "../route";
import { UnitBars } from "../components/UnitBars";
import { Section } from "../components/ui";
import { TimeTree } from "../components/TimeTree";
import { buildTree, passTree } from "../data/flame";
import { Timevars } from "../components/Timevars";
import { useMemo } from "react";

export function Overview({ m }: { m: Model }) {
  const b = m.view.build;
  const longest = [...m.units].sort((x, y) => m.wall(y) - m.wall(x))[0];
  const tree = useMemo(() => buildTree(m), [m]);
  const passes = useMemo(() => passTree(m, null), [m]);
  const walls = useMemo(() => new Map(m.units.map((u) => [u, m.wall(u)])), [m]);
  return (
    <div className="page">
      <Section
        title="Build"
        aside={<span className="head-value" title="Wall time of the build command">{dur(b.wall_ns)}</span>}
        note={
          longest !== undefined && (
            <>
              Wall time of the build command. Each bar is one of its {b.compiler_runs} compiler runs, on {b.cpus} CPUs. The longest,{" "}
              <a href={href.unit(longest)} className="mono">{basename(m.unitName(longest))}</a>, took {dur(m.wall(longest))} (
              {pct(m.wall(longest), b.wall_ns)} of the build).
            </>
          )
        }
      >
        <UnitBars m={m} values={walls} label="build" total={b.wall_ns} measure="wall" partition={false} />
      </Section>

      <Section
        title="Compile time"
        aside={<span className="head-value" title="Wall time of all compiler runs, summed">{dur(b.compiler_wall_ns)}</span>}
        note="Wall time of the compiler runs, summed, and what it went to. The same header or function in several units adds up."
      >
        <TimeTree m={m} root={tree} />
      </Section>

      <Section
        title="Optimization by pass"
        note="GCC's passes nested as in its pipeline, each with the time it took, summed over units; it includes passes that run on a unit as a whole (IPA)."
      >
        <TimeTree m={m} root={passes} initiallyOpen={() => true} />
      </Section>

      <Timevars m={m} unit={null} />

      {(b.ccache || b.unmeasured.length > 0) && (
        <div className="notes">
          {b.ccache && <p className="note">ccache is in use: units served from its cache were not compiled and are not included.</p>}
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
