// SPDX-License-Identifier: Apache-2.0
//
// A line of the sources that requests instances of templates: what it brings
// in over all units, as a chain.

import { useMemo } from "react";
import { Fact, NotFound, PageHead, Section } from "../components/ui";
import { dur, partlyEstimated, pct, plural } from "../format";
import { Tree } from "./CompileTree";
import { requestsTree, type WayRow } from "./Function";
import { useNamed } from "./hooks";

interface LineRow {
  file: string;
  path: string;
  project: boolean;
  line: number;
  text: string | null;
  function: string | null;
  front_ns: number;
  back_ns: number;
  est_ns: number;
  samples: number;
  units: number;
  all_units: number;
}

export function LinePage({ file, line, compile }: { file: string; line: number; compile: number }) {
  const rows = useNamed<LineRow>("request_line", { file, line });
  const ways = useNamed<WayRow>("line_requests", { file, line });
  const units = rows?.[0]?.units;
  const root = useMemo(() => (ways ? requestsTree(`line ${line}`, "place", ways, units) : null), [ways, line, units]);
  if (rows === null) return <div className="splash loading muted">Loading…</div>;
  const l = rows[0];
  if (!l) return <NotFound />;
  const all = l.front_ns + l.back_ns;
  return (
    <div className="page">
      <PageHead
        kind="line"
        title={`${l.path}:${l.line}`}
        mono
        sub={
          <>
            {l.function && (
              <>
                in <span className="mono">{l.function}</span>
                {l.project ? "" : " · "}
              </>
            )}
            {!l.project && "a file from outside of the project"}
          </>
        }
      />
      {l.text && <pre className="line-text mono">{l.text.trim()}</pre>}
      <Section
        title="What it requests"
        aside={
          <span className="head-value" title="The instances of templates this line requests first, and all they request in turn: the front end's time for them (in part estimated from samples) and optimizing those that are functions, summed over units; not the line's own parsing">
            {partlyEstimated(all, l.est_ns, l.samples)}
          </span>
        }
      >
        {root ? (
          <Tree
            root={root}
            initiallyOpen={(n) => n === root}
            facts={
              <>
                <Fact value={`${l.units} of ${l.all_units}`} label="units" title="Units in which it requests any" />
                <Fact value={dur(l.front_ns)} label="front end" title="Of it, the front end's time: instantiating, in part estimated from samples" />
                <Fact value={dur(l.back_ns)} label="optimization" title="Of it, optimizing the instances that are functions" />
                <Fact value={pct(all, compile)} label="of compile" title="Of the wall time of all compiler runs" />
                <Fact value={plural(root.children.length, "instance")} label="requested first" title="Instances it requests itself, in any unit" />
              </>
            }
          />
        ) : (
          <div className="splash loading muted">Loading…</div>
        )}
      </Section>
    </div>
  );
}
