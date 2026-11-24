// SPDX-License-Identifier: Apache-2.0
//
// One pass instance of GCC's pipeline, over all units or in one: its time
// with the units it was spent in, the functions it spent it on, and the
// passes nested in it.

import { useMemo } from "react";
import type { Model } from "../data/model";
import { passSubtree } from "../data/flame";
import { dur, pct } from "../format";
import { href } from "../route";
import { PassFunctions } from "../components/PassFunctions";
import { TimeTree } from "../components/TimeTree";
import { UnitBars } from "../components/UnitBars";
import { Fact, PageHead, Section } from "../components/ui";

export function PassPage({ m, node, unit }: { m: Model; node: number; unit: number | null }) {
  const tree = m.view.pass_tree;
  const byUnit = useMemo(() => m.passByUnit(node), [m, node]);
  const sub = useMemo(() => passSubtree(m, unit, node), [m, unit, node]);
  if (!tree || !(node < tree.parent.length) || (unit !== null && !(unit < m.nUnits))) {
    return (
      <div className="page">
        <PageHead title="Not found" />
        <p>
          <a href={href.overview}>Back to the overview</a>
        </p>
      </div>
    );
  }
  const name = (n: number) => m.str(tree.name[n]) + (tree.occurrence[n] > 1 ? ` #${tree.occurrence[n]}` : "");
  const ancestors: number[] = [];
  for (let at = tree.parent[node]; at >= 0; at = tree.parent[at]) ancestors.unshift(at);
  const total = unit === null ? [...byUnit.values()].reduce((a, b) => a + b, 0) : byUnit.get(unit) ?? 0;
  const nested = sub ? sub.children.some((c) => c.label !== "itself") : false;
  const whole = unit === null ? m.view.build.compiler_wall_ns : m.wall(unit);

  const share = <Fact value={pct(total, whole)} label={unit === null ? "of compile" : "of the unit"} title="With the passes nested in it; without garbage collection" />;

  return (
    <div className="page">
      <PageHead kind="pass" title={name(node)} mono sub={
        <>
        {ancestors.length > 0 && (
          <>
            In{" "}
            {ancestors.map((a, i) => (
              <span key={a}>
                {i > 0 && <span className="muted"> / </span>}
                <a className="mono" href={href.pass(a, unit)}>{name(a)}</a>
              </span>
            ))}
            {unit !== null ? ", " : ". "}
          </>
        )}
        {unit !== null && (
          <>
            {ancestors.length > 0 ? "in " : "In "}
            <a className="mono" href={href.unit(unit)}>{m.unitName(unit)}</a>. <a href={href.pass(node)}>All units</a>
          </>
        )}
        </>
      } />
      {unit === null && (
        <Section title="Time by unit" aside={<span className="head-value" title="Self time of the pass and of the passes nested in it">{dur(total)}</span>}>
          <UnitBars
            m={m}
            values={byUnit}
            label="all units"
            total={total}
            partition
            facts={
              <>
                <Fact value={`${byUnit.size} of ${m.nUnits}`} label="units" title="Units running it" />
                {share}
                <Fact value={m.passRuns().get(node) ?? 0} label="runs" title="Times it ran, over all units" />
              </>
            }
          />
        </Section>
      )}
      <Section title="Functions" aside={unit === null ? undefined : <span className="head-value" title="Self time of the pass and of the passes nested in it">{dur(total)}</span>}>
        <PassFunctions
          m={m}
          unit={unit}
          node={node}
          label={name(node)}
          total={total}
          facts={share}
        />
      </Section>
      {sub && nested && (
        <Section title="Nested passes">
          <TimeTree key={`${node}:${unit}`} m={m} root={sub} unit={unit} initiallyOpen={() => true} facts={share} />
        </Section>
      )}
    </div>
  );
}
