// SPDX-License-Identifier: Apache-2.0
//
// A line of the sources that requests instances of templates: what it brings
// in over all units, as a chain.

import { useMemo } from "react";
import { lineTree } from "../data/flame";
import { LINE_CHUNK, type Model } from "../data/model";
import { dur, partlyEstimated, pct, plural } from "../format";
import { href } from "../route";
import { TimeTree } from "../components/TimeTree";
import { Fact, NotFound, PageHead, Section } from "../components/ui";

export function RequestLinePage({ m, line }: { m: Model; line: number }) {
  const L = m.requestLines();
  const ok = line < L.file.length && Math.floor(line / LINE_CHUNK) < m.view.line_tree_parts;
  const tree = useMemo(() => {
    if (!ok) return null;
    const { front, back } = m.lineTrees(line);
    return lineTree(m, `line ${L.line[line]}`, front, back);
  }, [m, line, ok, L]);
  if (!ok || !tree) return <NotFound />;
  const file = L.file[line];
  const row = m.sourceRow(file);
  const place = `${m.str(file)}:${L.line[line]}`;
  const all = L.front_ns[line] + L.back_ns[line];
  const sub = (
    <>
      {L.function[line] >= 0 && <>in <span className="mono">{m.str(L.function[line])}</span> · </>}
      {row !== undefined ? <a href={href.source(row, null, L.line[line])}>its source</a> : "a file from outside of the project"}
    </>
  );
  return (
    <div className="page">
      <PageHead kind="line" title={place} mono sub={sub} />
      {L.text[line] >= 0 && <pre className="line-text mono">{m.str(L.text[line]).trim()}</pre>}
      <Section
        title="What it brings in"
        aside={<span className="head-value" title="The instances of templates this line requests first, and all they request in turn: the front end's time for them (in part estimated from samples) and optimizing those that are functions, summed over units; not the line's own parsing">{partlyEstimated(all, L.estimated_ns[line], L.samples[line])}</span>}
      >
        <TimeTree
          m={m}
          root={tree}
          initiallyOpen={(n) => n === tree}
          facts={
            <>
              <Fact value={`${L.units[line]} of ${m.nUnits}`} label="units" title="Units in which it requests any" />
              <Fact value={dur(L.front_ns[line])} label="front end" title="Of it, the front end's time: instantiating, in part estimated from samples" />
              <Fact value={dur(L.back_ns[line])} label="optimization" title="Of it, optimizing the instances that are functions" />
              <Fact value={pct(all, m.view.build.compiler_wall_ns)} label="of compile" title="Of the wall time of all compiler runs" />
              <Fact value={plural(tree.children.filter((c) => c.kind === "request").length, "instance")} label="requested first" title="Instances it requests itself, in any unit" />
            </>
          }
        />
      </Section>
    </div>
  );
}
