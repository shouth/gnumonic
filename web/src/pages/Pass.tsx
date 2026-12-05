// SPDX-License-Identifier: Apache-2.0
//
// One pass instance of GCC's pipeline, over all units or in one: its time
// with the units it was spent in, the functions it spent it on, and the
// passes nested in it.

import { useMemo } from "react";
import { BarTree, useTree } from "../components/BarTree";
import { Fact, NotFound, PageHead, Section } from "../components/ui";
import { layout, node, withParents, type FlameNode } from "../data/flame";
import { dur, pct } from "../format";
import { Tree } from "./CompileTree";
import { useAnswer, useNamed } from "./hooks";
import { passSubtree, type PassRow } from "./passes";
import { UnitShares } from "./shared";

interface UnitRow {
  unit: string;
  name: string;
  /** Of the pass, with the passes nested in it. */
  passes_ns: number;
  /** Times it ran there. */
  count: number;
}

export function PassPage({ pass, unit, compile }: { pass: string; unit: string; compile: number }) {
  const pipeline = useNamed<PassRow>("pass_tree");
  const units = useNamed<UnitRow>("pass_units", { pass });
  const fns = useNamed<{ function: string | null; name: string; ns: number }>("pass_functions", { pass, unit });
  const nested = useNamed<{ pass: string; ns: number }>("pass_nested", { pass, unit });
  const sub = useAnswer(nested ? `pass tree ${pass} ${unit}` : null, () =>
    passSubtree(nested!, pass, unit).then((b) => {
      if (!b) return null;
      b.kind = "root";
      b.parent = undefined;
      return layout(b);
    }),
  );
  const of = useMemo(() => new Map((pipeline ?? []).map((p) => [p.pass, p])), [pipeline]);
  const row = unit ? units?.find((u) => u.unit === unit) : undefined;
  const total = units ? (unit ? row?.passes_ns ?? 0 : units.reduce((a, u) => a + u.passes_ns, 0)) : 0;
  const functions = useMemo(() => {
    if (!fns) return null;
    // The largest by name; the rest, one row with no function.
    const children = [...fns]
      .sort((a, b) => b.ns - a.ns)
      .map((f) => {
        if (f.function === null) return node(f.name, "omitted", f.ns);
        const n = node(f.name, "fn", f.ns);
        n.link = `#/functions/${f.function}`;
        return n;
      });
    const listed = fns.reduce((a, f) => a + f.ns, 0);
    if (total > listed) children.push(node("not attributed to any function", "rest", total - listed));
    return withParents(node(of.get(pass)?.name ?? "?", "pass", total, undefined, children));
  }, [fns, total, of, pass]);
  if (!pipeline || !units) return <div className="splash loading muted">Loading…</div>;
  const p = of.get(pass);
  if (!p || (unit && !row)) return <NotFound />;
  const ancestors: PassRow[] = [];
  for (let at = p.parent; at !== null && of.has(at); at = of.get(at)!.parent) ancestors.unshift(of.get(at)!);
  const href = (x: string) => (unit ? `#/passes/${x}/units/${unit}` : `#/passes/${x}`);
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
                {row ? ", " : ". "}
              </>
            )}
            {row && (
              <>
                {ancestors.length > 0 ? "in " : "In "}
                <a className="mono" href={`#/units/${unit}`}>
                  {row.name}
                </a>
                . <a href={`#/passes/${pass}`}>All units</a>
              </>
            )}
          </>
        }
      />
      {!unit && (
        <Section title="Time by unit" aside={<span className="head-value" title="Self time of the pass and of the passes nested in it">{dur(total)}</span>}>
          <UnitShares
            rows={units}
            label="all units"
            facts={
              <>
                <Fact value={units.filter((u) => u.passes_ns > 0).length} label="units" title="Units running it" />
                {share}
                <Fact value={units.reduce((a, u) => a + u.count, 0)} label="times" title="Times it ran, over all units" />
              </>
            }
          />
        </Section>
      )}
      <Section title="Functions" aside={unit ? <span className="head-value" title="Self time of the pass and of the passes nested in it">{dur(total)}</span> : undefined}>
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
