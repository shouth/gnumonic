// SPDX-License-Identifier: Apache-2.0
//
// GCC's own timers (-ftime-report), where GCC reported them: the top-level
// timers other than the phases and the total, over all units or in one.

import { useMemo } from "react";
import { rowsOf, type Model } from "../data/model";
import { dur, pct } from "../format";
import { Table } from "./Table";
import { Section } from "./ui";

export function Timevars({ m, unit }: { m: Model; unit: number | null }) {
  const rows = useMemo(() => {
    if (unit === null) return m.timevars.map((t) => ({ name: t.name, wall: t.wall, units: t.units.size }));
    const T = m.view.timevars;
    return rowsOf(m.timevarRows, unit)
      .filter((i) => T.parent[i] < 0 && m.timevarMap.has(m.str(T.name[i])))
      .map((i) => ({ name: m.str(T.name[i]), wall: T.wall_ns[i], units: 1 }));
  }, [m, unit]);
  if (rows.length === 0) return null;
  const total = unit === null ? m.view.build.compiler_wall_ns : m.wall(unit);
  return (
    <Section
      title="GCC's own timers"
      note={
        unit === null
          ? `As GCC reported them with -ftime-report, in ${m.timevarUnits} of ${m.nUnits} units; they overlap.`
          : "As GCC reported them with -ftime-report; they overlap."
      }
    >
      <Table
        rows={rows}
        rowKey={(t) => t.name}
        noun="timers"
        sort="time"
        limit={15}
        search={(t) => t.name}
        columns={[
          { id: "name", label: "Timer", value: (t) => t.name, render: (t) => <span className="mono">{t.name.replace(/^\|/, "")}</span> },
          { id: "time", label: "Wall", num: true, value: (t) => t.wall, render: (t) => dur(t.wall) },
          { id: "share", label: unit === null ? "Of compile" : "Of the unit", num: true, width: "110px", value: (t) => t.wall, render: (t) => pct(t.wall, total) },
          ...(unit === null ? [{ id: "units", label: "Units", num: true, width: "70px", value: (t: { units: number }) => t.units }] : []),
        ]}
      />
    </Section>
  );
}
