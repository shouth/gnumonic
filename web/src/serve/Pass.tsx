// SPDX-License-Identifier: Apache-2.0
//
// One pass instance of GCC's pipeline, over all units or in one: its time
// with the units it was spent in, the functions it spent it on, and the
// passes nested in it.

import { useEffect, useMemo, useState } from "react";
import { BarTree, useTree } from "../components/BarTree";
import { Fact, NotFound, PageHead, Section } from "../components/ui";
import { layout, node, withParents, type FlameNode } from "../data/flame";
import { dur, pct } from "../format";
import { Tree } from "./CompileTree";
import { useNamed } from "./hooks";
import { passSubtree, type PassRow } from "./passes";
import { UnitShares } from "./shared";

interface UnitRow {
  run: string;
  name: string;
  front_ns: number;
  back_ns: number;
  runs: number;
}

/** The functions shown by name; the rest together. */
const LISTED = 200;

export function PassPage({ pass, run, compile }: { pass: string; run: string; compile: number }) {
  const pipeline = useNamed<PassRow>("pass_tree");
  const units = useNamed<UnitRow>("pass_units", { pass });
  const fns = useNamed<{ function: string; name: string; ns: number }>("pass_functions", { pass, run });
  const nested = useNamed<{ pass: string; ns: number }>("pass_nested", { pass, run });
  const [sub, setSub] = useState<FlameNode | null>(null);
  useEffect(() => {
    if (!nested) return;
    passSubtree(nested, pass, run).then((b) => {
      if (!b) return setSub(null);
      b.kind = "root";
      b.parent = undefined;
      setSub(layout(b));
    });
  }, [nested, pass, run]);
  const of = useMemo(() => new Map((pipeline ?? []).map((p) => [p.pass, p])), [pipeline]);
  const unit = run ? units?.find((u) => u.run === run) : undefined;
  const total = units ? (run ? unit?.front_ns ?? 0 : units.reduce((a, u) => a + u.front_ns, 0)) : 0;
  const functions = useMemo(() => {
    if (!fns) return null;
    const sorted = [...fns].sort((a, b) => b.ns - a.ns);
    const children = sorted.slice(0, LISTED).map((f) => {
      const n = node(f.name, "fn", f.ns);
      n.link = `#/functions/${f.function}`;
      return n;
    });
    const rest = sorted.slice(LISTED);
    if (rest.length > 0) children.push(node(`${rest.length} other functions`, "omitted", rest.reduce((a, f) => a + f.ns, 0)));
    const listed = fns.reduce((a, f) => a + f.ns, 0);
    if (total > listed) children.push(node("not attributed to any function", "rest", total - listed));
    return withParents(node(of.get(pass)?.name ?? "?", "pass", total, undefined, children));
  }, [fns, total, of, pass]);
  if (!pipeline || !units) return <div className="splash loading muted">Loading…</div>;
  const p = of.get(pass);
  if (!p || (run && !unit)) return <NotFound />;
  const ancestors: PassRow[] = [];
  for (let at = p.parent; at !== null && of.has(at); at = of.get(at)!.parent) ancestors.unshift(of.get(at)!);
  const href = (x: string) => (run ? `#/passes/${x}/units/${run}` : `#/passes/${x}`);
  const share = <Fact value={pct(total, compile)} label="of compile" title="With the passes nested in it; without garbage collection" />;
  return (
    <div className="page">
      <PageHead
        kind="pass"
        title={p.name}
        mono
        sub={
          <>
            {ancestors.length > 0 && (
              <>
                In{" "}
                {ancestors.map((a, i) => (
                  <span key={a.pass}>
                    {i > 0 && <span className="muted"> / </span>}
                    <a className="mono" href={href(a.pass)}>
                      {a.name}
                    </a>
                  </span>
                ))}
                {unit ? ", " : ". "}
              </>
            )}
            {unit && (
              <>
                {ancestors.length > 0 ? "in " : "In "}
                <a className="mono" href={`#/units/${run}`}>
                  {unit.name}
                </a>
                . <a href={`#/passes/${pass}`}>All units</a>
              </>
            )}
          </>
        }
      />
      {!run && (
        <Section title="Time by unit" aside={<span className="head-value" title="Self time of the pass and of the passes nested in it">{dur(total)}</span>}>
          <UnitShares
            rows={units.map((u) => ({ ...u, run: u.run }))}
            label="all units"
            facts={
              <>
                <Fact value={units.filter((u) => u.front_ns > 0).length} label="units" title="Units running it" />
                {share}
                <Fact value={units.reduce((a, u) => a + u.runs, 0)} label="runs" title="Times it ran, over all units" />
              </>
            }
          />
        </Section>
      )}
      <Section title="Functions" aside={run ? <span className="head-value" title="Self time of the pass and of the passes nested in it">{dur(total)}</span> : undefined}>
        {functions ? <Functions root={functions} facts={share} /> : <div className="splash loading muted">Loading…</div>}
      </Section>
      {sub && sub.children.some((c) => c.label !== "itself") && (
        <Section title="Nested passes">
          <Tree root={sub} initiallyOpen={() => true} facts={share} />
        </Section>
      )}
    </div>
  );
}

function Functions({ root, facts }: { root: FlameNode; facts: React.ReactNode }) {
  const tree = useTree(root);
  return <BarTree tree={tree} linkOf={(n) => n.link} facts={facts} />;
}
