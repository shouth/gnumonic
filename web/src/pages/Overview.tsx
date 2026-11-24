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
import { buildIncludeMap } from "../data/includeMap";
import { buildTree, repeatedCompiles, runsTree } from "../data/flame";
import { IncludeMap } from "../components/IncludeMap";
import { Timevars } from "../components/Timevars";
import { useMemo } from "react";

export function Overview({ m }: { m: Model }) {
  const b = m.view.build;
  const longest = [...m.units].sort((x, y) => m.wall(y) - m.wall(x))[0];
  const tree = useMemo(() => buildTree(m), [m]);
  const sum = (xs: number[] | undefined) => (xs ?? []).reduce((a, x) => a + x, 0);
  const own = sum((m.view.units.own_phases ?? []).map(sum));
  const write = sum(m.view.units.write_ns);
  const graph = useMemo(() => buildIncludeMap(m), [m]);
  const runs = useMemo(() => runsTree(m), [m]);
  const again = useMemo(() => repeatedCompiles(m), [m]);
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
              {m.units.some((u) => m.unitsOf(m.view.units.source[u]).length > 1) && (
                <>
                  {" "}
                  The runs of a source compiled several times are together, under the sum of their times (lighter).
                  {again.compiles > 0 && (
                    <>
                      {" "}
                      {again.compiles} runs repeat another one's source and options: {dur(again.wall)}, {pct(again.wall, b.compiler_wall_ns)} of compile time, beyond
                      compiling each once.
                    </>
                  )}
                </>
              )}
            </>
          )
        }
      >
        <UnitBars m={m} values={walls} label="build" total={b.wall_ns} measure="wall" partition={false} rows={runs} />
      </Section>

      <Section
        title="Compile time"
        aside={<span className="head-value" title="Wall time of all compiler runs, summed">{dur(b.compiler_wall_ns)}</span>}
        note={
          <>
            Wall time of the compiler runs, summed, and what it went to. The same header or function in several units adds up.
            {own > 0 && (
              <>
                {" "}
                It includes {dur(own)} of gnumonic's own work; writing its records after each run took {dur(write)} more.
              </>
            )}
          </>
        }
      >
        <TimeTree m={m} root={tree} />
      </Section>

      {graph && (
        <Section
          title="Includes of the project"
          note="The #include directives in the project's files, also those that read nothing because the file was already read. Headers from outside are shown where the project includes them."
        >
          <IncludeMap m={m} graph={graph} />
        </Section>
      )}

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
