// SPDX-License-Identifier: Apache-2.0
//
// One unit: when it ran in the build, its compile time by what caused it,
// what it included, and how it was compiled.

import { useMemo } from "react";
import { Timeline, type TimelineRun } from "../components/Timeline";
import { Fact, FoldedSection, NotFound, PageHead, Section } from "../components/ui";
import { bytes, dur, pct } from "../format";
import { CompileTree } from "./CompileTree";
import { useNamed } from "./hooks";
import { Includes, Timers } from "./shared";
import { FileViews, sourceHref } from "./Source";

interface RunRow {
  run: string;
  name: string;
  source: string | null;
  source_name: string | null;
  variant: string | null;
  argv: string[];
  start_ns: number;
  end_ns: number;
  share_ns: number;
  cpu_ns: number;
  peak_rss_bytes: number;
  errors: boolean;
  in_report: boolean;
  compiles: number;
}

interface TimelineRow {
  run: string;
  name: string;
  start_ns: number;
  end_ns: number;
  errors: boolean;
  in_report: boolean;
}

export function UnitPage({ run, wall }: { run: string; wall: number }) {
  const rows = useNamed<RunRow>("run", { run });
  const all = useNamed<TimelineRow>("runs");
  const phases = useNamed<{ phase: string; ns: number }>("phases", { run });
  const timeline = useMemo(() => {
    if (!all) return null;
    const runs: TimelineRun[] = all.map((r) => ({ name: r.name, start: r.start_ns, end: r.end_ns, inReport: r.in_report, errors: r.errors, link: r.in_report ? `#/units/${r.run}` : undefined }));
    const self = all.findIndex((r) => r.run === run);
    return { runs, self: new Map([[self, all[self]?.end_ns - all[self]?.start_ns]]) };
  }, [all, run]);
  if (rows === null) return <div className="splash loading muted">Loading…</div>;
  const u = rows[0];
  if (!u || !u.in_report) return <NotFound />;
  const time = u.end_ns - u.start_ns;
  return (
    <div className="page">
      <PageHead
        kind="unit"
        title={u.name}
        mono
        views={u.source ? <FileViews times={`#/units/${run}`} source={sourceHref(u.source, run)} shown="times" /> : undefined}
        sub={
          <>
            {u.compiles > 1 && <>One of {u.compiles} compiles of {u.source_name} </>}
            {u.errors && <span className="err">The compiler reported errors.</span>}
          </>
        }
      />
      <Section title="Wall" aside={<span className="head-value" title="From the start to the end of the compiler run">{dur(time)}</span>}>
        {timeline && <Timeline runs={timeline.runs} wall={wall} highlight={{ units: timeline.self, label: "wall" }} lane={8} />}
      </Section>
      <Section title="Inside this unit">
        {phases ? (
          <CompileTree
            run={run}
            label={u.name}
            total={time}
            phases={phases}
            facts={
              <>
                <Fact value={pct(u.share_ns, wall)} label="of the build" title="The build's wall time divided among the compilers running at each instant" />
                <Fact value={dur(u.cpu_ns)} label="CPU" title="User and system time of the compiler run" />
                <Fact value={bytes(u.peak_rss_bytes)} label="memory" title="Peak resident set size of the compiler run" />
              </>
            }
          />
        ) : (
          <div className="splash loading muted">Loading…</div>
        )}
      </Section>
      <Includes run={run} title="Includes" source={u.source ?? undefined} />
      <Timers run={run} total={time} />
      <FoldedSection title="Compiler command">
        <pre className="cmd mono">{u.argv.join(" ")}</pre>
      </FoldedSection>
    </div>
  );
}
