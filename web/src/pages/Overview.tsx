// SPDX-License-Identifier: Apache-2.0
//
// The build at a glance: a few numbers, when each compiler ran, and the top
// items of each list.

import type { Model } from "../data/model";
import { abbreviate, basename, dur, pct } from "../format";
import { href } from "../route";
import { Timeline } from "../components/Timeline";
import { Ranking, Section, Stats } from "../components/ui";

export function Overview({ m }: { m: Model }) {
  const b = m.view.build;
  const slowest = [...m.units].sort((x, y) => m.wall(y) - m.wall(x));
  const longest = slowest[0];
  return (
    <div className="page">
      <Stats
        items={[
          { label: "Build", value: dur(b.wall_ns), note: `${b.compiler_runs} compiler runs`, title: "Wall time of the build command" },
          {
            label: "Compile time",
            value: dur(b.compiler_wall_ns),
            note: "summed over compiler runs",
            title: "Wall time of all compiler processes, summed",
          },
          {
            label: "Parallelism",
            value: b.average_parallelism.toFixed(1),
            note: `compilers at once on average, ${b.cpus} CPUs`,
            title: "Average number of compilers running while any was running",
          },
          {
            label: "Repeated optimization",
            value: dur(m.repeatedTotal),
            note: `${pct(m.repeatedTotal, b.compiler_wall_ns)} of compile time`,
            title: "Time optimizing functions that another unit also optimizes",
          },
        ]}
      />

      <Section
        title="Timeline"
        note={
          longest !== undefined && (
            <>
              Each bar is one compiler run. The longest,{" "}
              <a href={href.unit(longest)} className="mono">{basename(m.unitName(longest))}</a>, took {dur(m.wall(longest))} (
              {pct(m.wall(longest), b.wall_ns)} of the build).
            </>
          )
        }
      >
        <Timeline m={m} />
      </Section>

      <div className="columns">
        <Section title="Slowest units" note="Wall time of the compiler run">
          <Ranking
            items={slowest.slice(0, 5).map((u) => ({ href: href.unit(u), label: m.unitName(u), value: m.wall(u) }))}
            more={{ href: href.units, label: `All ${m.nUnits} units` }}
          />
        </Section>
        <Section title="Functions and templates" note="Optimization time, summed over units">
          <Ranking
            items={m.groups.slice(0, 5).map((g) => ({ href: href.group(g.group), label: abbreviate(m.str(g.group), 60), value: g.total }))}
            more={{ href: href.functions, label: `All ${m.groups.length} functions and templates` }}
          />
        </Section>
        <Section title="Headers" note="Preprocessing time, summed over the units including them">
          <Ranking
            items={m.headers.slice(0, 5).map((h) => ({ href: href.header(h.file), label: m.str(h.file), value: h.preprocess }))}
            more={{ href: href.headers, label: `All ${m.headers.length} headers` }}
          />
        </Section>
      </div>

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
