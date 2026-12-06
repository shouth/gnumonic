// SPDX-License-Identifier: Apache-2.0
//
// A line of the sources that requests instances of templates: what it brings
// in over all units, as a chain.

import { Fact, NotFound, PageHead, Section } from "../components/ui";
import { dur, partlyEstimated, pct, plural } from "../format";
import { Tree, useBuiltTree } from "./CompileTree";
import { useNamed } from "./hooks";
import { HeadLinks } from "./HeadLinks";

interface LineRow {
  file: string;
  path: string;
  project: boolean;
  line: number;
  text: string | null;
  function: string | null;
  /** The function the line is in, where it is known. */
  function_id: string | null;
  parse_ns: number;
  passes_ns: number;
  est_ns: number;
  samples: number;
  units: number;
  all_units: number;
  /** Instances it requests itself, in any unit. */
  first: number;
}

export function LinePage({ file, line, compile }: { file: string; line: number; compile: number }) {
  const rows = useNamed<LineRow>("request_line", { file, line });
  const root = useBuiltTree("requests", "", `line:${file}:${line}`);
  if (root) root.unitCount = rows?.[0]?.units;
  if (rows === null) return <div className="splash loading muted">Loading…</div>;
  const l = rows[0];
  if (!l) return <NotFound />;
  const all = l.parse_ns + l.passes_ns;
  return (
    <div className="page">
      <PageHead
        kind="line"
        title={`${l.path}:${l.line}`}
        mono
        links={
          <HeadLinks
            data={[{ kind: "Function", to: l.function_id ? [{ href: `#/functions/${l.function_id}`, name: l.function ?? "?" }] : [] }]}
            source={{ file, path: l.path, line }}
          />
        }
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
          <span className="head-value" title="The instances of templates this line requests first, and all they request in turn: the time parsing them (in part estimated from samples) and optimizing those that are functions, summed over units; not the line's own parsing">
            {partlyEstimated(all, l.est_ns, l.samples)}
          </span>
        }
      >
        {root ? (
          <Tree
            root={root}
            fill={false}
            initiallyOpen={(n) => n === root || n.parent === root}
            facts={
              <>
                <Fact value={`${l.units} of ${l.all_units}`} label="units" title="Units in which it requests any" />
                <Fact value={dur(l.parse_ns)} label="parsing" title="Of it, parsing: instantiating, in part estimated from samples" />
                <Fact value={dur(l.passes_ns)} label="optimization" title="Of it, optimizing the instances that are functions" />
                <Fact value={pct(all, compile)} label="of compile" title="Of the wall time of all units" />
                <Fact value={plural(l.first, "instance")} label="requested first" title="Instances it requests itself, in any unit" />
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
