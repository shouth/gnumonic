// SPDX-License-Identifier: Apache-2.0
//
// One function: its body in the front end and its optimization, what it
// requests, where it is requested from, and the code it was compiled to.

import { useEffect, useMemo, useState, type ReactNode } from "react";
import { BarTree, useTree } from "../components/BarTree";
import { Table } from "../components/Table";
import { CppName, Fact, Name, NotFound, PageHead, Section } from "../components/ui";
import { layout, node, withParents, withRest, type FlameNode } from "../data/flame";
import { abbreviate, dur, functionParts, pathParts, pct, plural } from "../format";
import { query, setQuery } from "../route";
import { instanceName, KINDS, Tree } from "./CompileTree";
import { useNamed } from "./hooks";
import { functionPasses } from "./passes";
import type { UnitShare } from "./shared";

interface FunctionRow {
  function: string;
  name: string;
  file: string | null;
  path: string | null;
  line: number | null;
  declared_inline: boolean;
  template: string | null;
  template_name: string | null;
  is_template: boolean | null;
  body_ns: number;
  body_units: number;
  passes_ns: number;
  passes_units: number;
  main_ns: number;
  insns: number;
  code_units: number;
  inlined_copies: number;
  inlined_insns: number;
  inlined_units: number;
  units: number;
  all_units: number;
}

const count = (n: number) => n.toLocaleString("en-US");
const loading = <div className="splash loading muted">Loading…</div>;

export function FunctionPage({ fn, compile }: { fn: string; compile: number }) {
  const rows = useNamed<FunctionRow>("function", { function: fn });
  const units = useNamed<UnitShare>("function_units", { function: fn });
  if (rows === null) return loading;
  const f = rows[0];
  if (!f) return <NotFound />;
  const time = f.body_ns + f.passes_ns;
  return (
    <div className="page">
      <PageHead
        kind="function"
        title={<CppName parts={functionParts(f.name)} />}
        mono
        sub={
          <>
            {f.path ? (
              <span className="mono">
                <Name parts={pathParts(f.line !== null ? `${f.path}:${f.line}` : f.path)} />
              </span>
            ) : (
              <span className="muted">unknown</span>
            )}
            {f.is_template && f.template && (
              <>
                {" "}· instance of{" "}
                <a className="mono" href={`#/templates/${f.template}`}>
                  {abbreviate(f.template_name ?? "?", 60)}
                </a>
              </>
            )}
            <span title="Declared inline, also by being defined in a class or constexpr"> · {f.declared_inline ? "inline" : "not inline"}</span>
          </>
        }
      />
      <Times f={f} units={units} compile={compile} time={time} />
      <Requests f={f} compile={compile} />
      <Origins fn={fn} />
      {f.insns > 0 && (
        <Section
          title="Its code"
          aside={
            <span className="head-value" title={`What GCC compiled it to, but debug instructions, summed over the ${plural(f.code_units, "unit")} that did; with what was inlined into it, which its optimization took the time of`}>
              {count(f.insns)} instructions
            </span>
          }
        >
          <Code fn={fn} way="into" own={f.insns} ownUnits={f.code_units} />
        </Section>
      )}
      {f.inlined_copies > 0 && (
        <Section
          title="Inlined into"
          aside={
            <span className="head-value" title={`Copies of its body that inlining left in other functions, in ${plural(f.inlined_units, "unit")}, and their instructions: those functions' optimization took the time of them`}>
              {count(f.inlined_copies)}× · {count(f.inlined_insns)} instructions
            </span>
          }
        >
          <Code fn={fn} way="from" own={f.inlined_insns} />
        </Section>
      )}
    </div>
  );
}

/** What one unit takes for it: the median, and the least and the most where they differ much. */
function PerUnit({ units, all }: { units: UnitShare[]; all: number }) {
  const each = units.map((u) => u.front_ns + u.back_ns).filter((ns) => ns > 0).sort((a, b) => a - b);
  if (each.length === 0) return null;
  const median = each[Math.floor(each.length / 2)];
  const [least, most] = [each[0], each[each.length - 1]];
  const spread = most > 2 * least;
  return (
    <>
      <Fact value={`${each.length} of ${all}`} label="units" title="Units with its body or that optimize it: each does it again" />
      <Fact value={dur(median)} label="per unit" title={`What one unit takes for it (its body and optimizing it), the median of the units${spread ? "" : `; from ${dur(least)} to ${dur(most)}`}`} />
      {spread && (
        <Fact
          value={`${dur(least)} – ${dur(most)}`}
          label="by unit"
          title="The least and the most one unit takes for it. Units differ: some only parse its body and do not optimize it (it is unused there, or left to another unit); or their flags, or what they inline, differ"
        />
      )}
    </>
  );
}

/** Its body and its optimization: the passes over all units, or each unit with its passes. */
function Times({ f, units, compile, time }: { f: FunctionRow; units: UnitShare[] | null; compile: number; time: number }) {
  const [byUnit, setByUnitState] = useState(() => query().get("tree") === "units");
  const setByUnit = (b: boolean) => {
    setByUnitState(b);
    setQuery({ tree: b ? "units" : null });
  };
  const [root, setRoot] = useState<FlameNode | null>(null);
  useEffect(() => {
    if (!units) return;
    let live = true;
    const unitNode = (u: UnitShare, ns: number, children: FlameNode[] = []) => {
      const n = node(u.name, "unit", ns, undefined, children);
      n.link = `#/units/${u.run}`;
      return n;
    };
    const build = async () => {
      const its = node("its body", "part", f.body_ns);
      its.title = byUnit ? "Parsing its body (or instantiating it), by unit" : "Parsing its body (or instantiating it)";
      its.unitCount = f.body_units;
      if (byUnit) its.children = units.filter((u) => u.front_ns > 0).map((u) => unitNode(u, u.front_ns)).sort((a, b) => b.value - a.value);
      const front = node("front end", "phase", f.body_ns, "frontend", [its]);
      front.title = "The front end's time in the bodies";
      front.unitCount = f.body_units;
      const back = node("optimization", "phase", f.passes_ns, "backend");
      back.title = "The time of the optimization passes";
      back.unitCount = f.passes_units;
      if (byUnit) {
        back.children = units
          .filter((u) => u.back_ns > 0)
          .map((u) => {
            const n = unitNode(u, u.back_ns);
            n.load = () => functionPasses(u.run, f.function).then((p) => withRest(node("", "part", u.back_ns, undefined, p), "not attributed to passes").children);
            return n;
          })
          .sort((a, b) => b.value - a.value);
      } else {
        back.children = await functionPasses("", f.function);
        withRest(back, "not attributed to passes");
      }
      // Sums over units, as all below them.
      for (const n of [its, front, back]) n.summed = true;
      const r = node(f.name, "root", time, undefined, [front, back].filter((n) => n.value > 0));
      r.inOrder = true;
      if (live) setRoot(layout(r));
    };
    build();
    return () => {
      live = false;
    };
  }, [f, units, byUnit, time]);
  if (time === 0) return null;
  return (
    <Section
      title="Front end and optimization"
      aside={
        <>
          <span className="head-value" title="The front end's time in its body, and the time of the optimization passes, summed over units; without what it requests">
            {dur(time)}
          </span>
          <nav className="modes" aria-label="Show the time by">
            <button className={byUnit ? undefined : "active"} onClick={() => setByUnit(false)} title="Passes summed over the units">
              Passes
            </button>
            <button className={byUnit ? "active" : undefined} onClick={() => setByUnit(true)} title="Each unit, with its passes">
              By unit
            </button>
          </nav>
        </>
      }
    >
      {root && units ? (
        <Tree
          key={byUnit ? "units" : "passes"}
          root={root}
          facts={
            <>
              <PerUnit units={units} all={f.all_units} />
              {f.passes_ns > 0 && <Fact value={pct(f.passes_ns, compile)} label="optimizing" title="The time optimizing it, of the wall time of all compiler runs" />}
              {f.main_ns > 0 && <Fact value={dur(f.main_ns)} label="all_passes" title="Optimizing it and generating its code, after GCC looked at the whole unit (GCC's list all_passes)" />}
            </>
          }
        />
      ) : (
        loading
      )}
    </Section>
  );
}

export interface WayRow {
  path: string;
  parent: string | null;
  instance: string | null;
  kind: string | null;
  name: string | null;
  arguments: string | null;
  template: string | null;
  front_ns: number;
  est_ns: number;
  samples: number;
  back_ns: number;
  units: number;
}

/**
 * The instances it requests, and what they request in turn, over all units: the same instance under the same one
 * together, wherever it was requested from; each with its front end's time (blue) and optimization's (orange) and all
 * below it.
 */
export function requestsTree(label: string, kind: FlameNode["kind"], rows: WayRow[], units?: number): FlameNode {
  interface Acc {
    row?: WayRow;
    front: number;
    back: number;
    est: number;
    samples: number;
    units: number;
    children: Map<string, Acc>;
  }
  const make = (row?: WayRow): Acc => ({ row, front: 0, back: 0, est: 0, samples: 0, units: 0, children: new Map() });
  const byPath = new Map(rows.map((r) => [r.path, r]));
  const top = make();
  const at = new Map<string, Acc>();
  // Parents first: a way's place is that of the one above it.
  const place = (r: WayRow): Acc => {
    const known = at.get(r.path);
    if (known) return known;
    const parentRow = r.parent !== null ? byPath.get(r.parent) : undefined;
    const up = parentRow ? place(parentRow) : top;
    const id = r.instance ?? `p${r.path}`;
    let a = up.children.get(id);
    if (!a) up.children.set(id, (a = make(r)));
    a.front += r.front_ns;
    a.back += r.back_ns;
    a.est += r.est_ns;
    a.samples += r.samples;
    a.units = Math.max(a.units, r.units);
    at.set(r.path, a);
    return a;
  };
  rows.forEach(place);
  const build = (a: Acc, root: boolean): { n: FlameNode; est: number; samples: number } => {
    const kids = [...a.children.values()].map((c) => build(c, false)).filter((c) => c.n.value > 0);
    const front = a.front + kids.reduce((s, c) => s + (c.n.parts?.[0].value ?? 0), 0);
    const back = a.back + kids.reduce((s, c) => s + (c.n.parts?.[1].value ?? 0), 0);
    const est = a.est + kids.reduce((s, c) => s + c.est, 0);
    const samples = a.samples + kids.reduce((s, c) => s + c.samples, 0);
    const others = a.row?.kind === "others";
    const n = root
      ? node(label, kind, front + back)
      : others
        ? node(a.row?.name ?? "others", "omitted", front + back)
        : node(instanceName({ name: a.row?.name ?? "?", arguments: a.row?.arguments ?? null }), "request", front + back);
    n.parts = [
      { value: front, tone: "front" },
      { value: back, tone: "back" },
    ];
    if (others) n.title = "Each smaller than those shown: this report keeps the largest; gnumonic serve shows all";
    else if (!root) {
      n.title = KINDS[a.row?.kind ?? ""] ?? "Its front end's time and optimization, with all it requests in turn";
      if (a.row?.template) n.link = `#/templates/${a.row.template}`;
      if (a.units > 0) n.unitCount = a.units;
      if (est * 2 > n.value) n.samples = samples;
    }
    n.children = kids.map((c) => c.n).sort((x, y) => y.value - x.value);
    if (root && units) n.unitCount = units;
    return { n, est, samples };
  };
  return layout(build(top, true).n);
}

function Requests({ f, compile }: { f: FunctionRow; compile: number }) {
  const rows = useNamed<WayRow>("function_requests", { function: f.function });
  const root = useMemo(() => (rows ? requestsTree(f.name, "fn", rows, f.units) : null), [rows, f.name]);
  if (!root || root.value === 0) return null;
  return (
    <Section
      title="What it requests"
      aside={
        <span className="head-value" title="The instances of templates it requests first, and all they request in turn: the front end's time for them (in part estimated from samples) and optimizing those that are functions, summed over units; not its own time">
          {dur(root.value)}
        </span>
      }
    >
      <Tree
        root={root}
        initiallyOpen={(n) => n === root}
        facts={
          <>
            <Fact value={dur(root.parts![0].value)} label="front end" title="Of it, the front end's time: instantiating, in part estimated from samples" />
            <Fact value={dur(root.parts![1].value)} label="optimization" title="Of it, optimizing the instances that are functions" />
            <Fact value={pct(root.value, compile)} label="of compile" title="Of the wall time of all compiler runs" />
          </>
        }
      />
    </Section>
  );
}

interface OriginRow {
  file: string | null;
  path: string | null;
  line: number | null;
  text: string | null;
  function: string | null;
  run: string;
  run_name: string;
  ns: number;
}

/**
 * Where in each unit what needs it first starts, as GCC's "required from here" tells: a line of the unit's source or
 * of a header it includes, with what the units it is the place of take for it. Only the first is told: other places
 * can need it too.
 */
function Origins({ fn }: { fn: string }) {
  const rows = useNamed<OriginRow>("function_origins", { function: fn });
  const root = useMemo(() => {
    if (!rows || rows.length === 0) return null;
    const places = new Map<string, FlameNode>();
    for (const r of rows) {
      const key = `${r.file}:${r.line}`;
      let p = places.get(key);
      if (!p) {
        const label = r.path ? `${r.path}:${r.line}` : "where, not known";
        p = node(label, r.path ? "place" : "part", 0);
        p.name = label;
        if (r.file && r.path) p.link = `#/sources/${r.file}?line=${r.line}`;
        if (r.text) {
          p.gloss = r.text.trim();
          p.glossIsCode = true;
        }
        p.title = r.function ? `In ${r.function}` : r.path ? undefined : "GCC tells no file of where it starts";
        p.summed = true;
        places.set(key, p);
      }
      const u = node(r.run_name, "unit", r.ns);
      u.link = `#/units/${r.run}`;
      p.children.push(u);
      p.value += r.ns;
    }
    for (const p of places.values()) {
      p.unitCount = p.children.length;
      p.children.sort((a, b) => b.value - a.value);
    }
    const children = [...places.values()].sort((a, b) => b.value - a.value || b.children.length - a.children.length);
    return withParents(node("all places", "root", children.reduce((a, c) => a + c.value, 0), undefined, children));
  }, [rows]);
  if (!root) return null;
  return (
    <Section title="Requested from" aside={<span className="head-value" title="Places in the units' sources where what needs it first starts">{plural(root.children.length, "place")}</span>}>
      <OriginBars root={root} facts={<Fact value={dur(root.value)} label="in all" title="What the units take for it (its body and optimizing it), summed" />} />
    </Section>
  );
}

function OriginBars({ root, facts }: { root: FlameNode; facts: ReactNode }) {
  const tree = useTree(root, (n) => root.children.length === 1 && n.parent === root);
  return <BarTree tree={tree} linkOf={(n) => n.link} facts={facts} partition />;
}

export interface CodeRow {
  function: string;
  name: string;
  insns: number;
  copies: number;
  units: number;
}

/** What its code is made of (way 'into': its own and the functions inlined into it), or where inlining left copies of it ('from'). */
function Code({ fn, way, own, ownUnits }: { fn: string; way: "into" | "from"; own: number; ownUnits?: number }) {
  const rows = useNamed<CodeRow>("function_inlined", { function: fn, way });
  const all = useMemo(() => {
    if (!rows) return null;
    const inlined = rows.reduce((a, r) => a + r.insns, 0);
    if (way === "from") return rows;
    return [{ function: "", name: "its own", insns: own - inlined, copies: 0, units: ownUnits ?? 0 }, ...rows];
  }, [rows, way, own, ownUnits]);
  if (!all) return loading;
  return (
    <Table<CodeRow>
      rows={all}
      rowKey={(r) => r.function || "own"}
      href={(r) => (r.function ? `#/functions/${r.function}` : undefined)}
      noun={way === "into" ? "parts" : "functions"}
      sort="insns"
      limit={12}
      columns={[
        {
          id: "name", label: way === "into" ? "Part" : "Into", value: (r) => r.name,
          render: (r) => (r.function ? <span className="mono"><CppName parts={functionParts(r.name)} /></span> : <span className="muted" title="What is of no function inlined into it">{r.name}</span>),
        },
        { id: "insns", label: "Instructions", num: true, bar: true, tone: "back", value: (r) => r.insns, render: (r) => count(r.insns) },
        { id: "copies", label: "Copies", num: true, title: "Copies inlining left", value: (r) => r.copies, render: (r) => (r.copies ? count(r.copies) : "–") },
        { id: "units", label: "Units", num: true, title: "Units with them", value: (r) => r.units, render: (r) => r.units || "–" },
      ]}
    />
  );
}
