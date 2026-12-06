// SPDX-License-Identifier: Apache-2.0
//
// One template: its instances, where they are requested from, what they
// request, and the code those that are functions were compiled to.

import { useMemo, useState } from "react";
import { BarTree, useTree } from "../components/BarTree";
import { Table } from "../components/Table";
import { CppName, Fact, Name, NotFound, PageHead, Section, SelectionBar } from "../components/ui";
import { node, withParents, type FlameNode } from "../data/flame";
import { dur, estimate, functionParts, partlyEstimated, pathParts, pct, plural } from "../format";
import { query, setQuery } from "../route";
import { instanceName, Tree, useBuiltTree } from "./CompileTree";
import { HeadLinks, sourceHref } from "./HeadLinks";
import { phaseTime } from "../data/tree";
import { served } from "../db/api";
import { useNamed } from "./hooks";

interface TemplateRow {
  template: string;
  name: string;
  file: string | null;
  path: string | null;
  line: number | null;
  kind: string;
  self_est_ns: number;
  incl_est_ns: number;
  samples: number;
  passes_ns: number;
  units: number;
  instances: number;
  all_units: number;
}

const KIND: Record<string, string> = { function: "function template", class: "class template", variable: "variable template", match: "template" };
const count = (n: number) => n.toLocaleString("en-US");
const loading = <div className="splash loading muted">Loading…</div>;

export function TemplatePage({ template, compile }: { template: string; compile: number }) {
  const rows = useNamed<TemplateRow>("template", { template });
  if (rows === null) return loading;
  const t = rows[0];
  if (!t) return <NotFound />;
  return (
    <div className="page">
      <PageHead
        kind={KIND[t.kind] ?? "template"}
        title={<CppName parts={functionParts(t.name)} />}
        mono
        links={t.file && t.path ? <HeadLinks source={{ file: t.file, path: t.path, line: t.line ?? undefined }} /> : undefined}
        sub={
          t.path ? (
            <span className="mono">
              <Name parts={pathParts(t.line ? `${t.path}:${t.line}` : t.path)} />
            </span>
          ) : (
            <span className="muted">unknown</span>
          )
        }
      />
      <Instances t={t} />
      <Origins template={template} />
      <Requests t={t} compile={compile} />
      <Code template={template} />
    </div>
  );
}

interface InstanceRow {
  instance: string;
  kind: string;
  name: string | null;
  arguments: string | null;
  function: string | null;
  parse_ns: number;
  samples: number;
  passes_ns: number;
  units: number;
}

function Instances({ t }: { t: TemplateRow }) {
  const rows = useNamed<InstanceRow>("template_instances", { template: t.template });
  // Estimated, of a part of the samples.
  const part = (ns: number) => estimate(ns, (t.samples * ns) / Math.max(t.incl_est_ns, 1));
  return (
    <Section
      title="Its instances"
      aside={
        <span className="head-value" title="Parsing its instances (estimated from samples) and optimizing them, summed over units; without the instances they request">
          {partlyEstimated(t.self_est_ns + t.passes_ns, t.self_est_ns, (t.samples * t.self_est_ns) / Math.max(t.incl_est_ns, 1))}
        </span>
      }
    >
      <SelectionBar name="all instances">
        {t.units > 0 && <Fact value={`${t.units} of ${t.all_units}`} label="units" title="Units that instantiate it or match it" />}
        {t.instances > 0 && <Fact value={t.instances} label={t.instances === 1 ? "instance" : "instances"} title="Distinct instances (with which arguments) that units instantiate" />}
        <Fact value={part(t.self_est_ns)} label="parsing" title="Parsing its instances, without the instances they request; estimated from samples" />
        {t.passes_ns > 0 && <Fact value={dur(t.passes_ns)} label="optimization" title="Optimizing its instances that are functions; measured" />}
      </SelectionBar>
      {rows ? (
        <Table<InstanceRow>
          rows={rows}
          rowKey={(r) => r.instance}
          href={(r) => (r.function ? `#/functions/${r.function}` : undefined)}
          noun="instances"
          sort="time"
          limit={20}
          search={(r) => instanceName(r)}
          columns={[
            { id: "name", label: "Instance", value: (r) => instanceName(r), render: (r) => <span className="mono"><CppName parts={functionParts(r.kind === "match" ? "matching" : instanceName(r))} /></span> },
            {
              id: "time", label: "Time", num: true, bar: true,
              title: "Parsing it, without what it requests (blue, estimated from samples), and optimizing it (orange), summed over units",
              value: (r) => r.parse_ns + r.passes_ns,
              parts: (r) => [{ value: r.parse_ns, tone: "parse", hatched: true }, { value: r.passes_ns, tone: "optimization" }],
              render: (r) => partlyEstimated(r.parse_ns + r.passes_ns, r.parse_ns, r.samples),
            },
            { id: "units", label: "Units", num: true, title: "Units that instantiate it", value: (r) => r.units, render: (r) => r.units || "–" },
          ]}
        />
      ) : (
        loading
      )}
    </Section>
  );
}

interface OriginRow {
  file: string | null;
  path: string | null;
  line: number | null;
  text: string | null;
  place_function: string | null;
  function: string;
  name: string;
  unit: string;
  unit_name: string;
  ns: number;
}

/**
 * Where its instances that are functions are requested from first, by place, as GCC's "required from here" tells:
 * what those take in the units it is the place of; each place folds open to the instances it requests, and those to
 * the units.
 */
function Origins({ template }: { template: string }) {
  const rows = useNamed<OriginRow>("template_origins", { template });
  const root = useMemo(() => {
    if (!rows || rows.length === 0) return null;
    const places = new Map<string, FlameNode>();
    const fns = new Map<string, FlameNode>();
    const units = new Map<FlameNode, Set<string>>();
    for (const r of rows) {
      const key = `${r.file}:${r.line}`;
      let p = places.get(key);
      if (!p) {
        const label = r.path ? `${r.path}:${r.line}` : "where, not known";
        p = node(label, r.path ? "place" : "part", 0);
        p.name = label;
        if (r.file && r.path && served()) p.link = sourceHref(r.file, "", r.line ?? undefined);
        if (r.text) {
          p.gloss = r.text.trim();
          p.glossIsCode = true;
        }
        p.title = r.place_function ? `In ${r.place_function}` : r.path ? undefined : "GCC tells no file of where it starts";
        places.set(key, p);
        units.set(p, new Set());
      }
      let f = fns.get(key + " " + r.function);
      if (!f) {
        f = node(r.name, "fn", 0);
        f.link = `#/functions/${r.function}`;
        fns.set(key + " " + r.function, f);
        p.children.push(f);
      }
      const u = node(r.unit_name, "unit", r.ns);
      u.link = `#/units/${r.unit}`;
      f.children.push(u);
      f.value += r.ns;
      p.value += r.ns;
      units.get(p)!.add(r.unit);
    }
    for (const p of places.values()) {
      p.unitCount = units.get(p)!.size;
      for (const f of p.children) {
        f.unitCount = f.children.length;
        f.children.sort((a, b) => b.value - a.value);
      }
      p.children.sort((a, b) => b.value - a.value);
    }
    const children = [...places.values()].sort((a, b) => b.value - a.value);
    return withParents(node("all places", "root", children.reduce((a, c) => a + c.value, 0), undefined, children));
  }, [rows]);
  if (!root) return null;
  return (
    <Section title="Requested from" aside={<span className="head-value" title="Places in the units' sources where what needs its instances that are functions first starts">{plural(root.children.length, "place")}</span>}>
      <OriginBars root={root} />
    </Section>
  );
}

function OriginBars({ root }: { root: FlameNode }) {
  const tree = useTree(root, (n) => root.children.length === 1 && n.parent === root);
  return <BarTree tree={tree} linkOf={(n) => n.link} facts={<Fact value={dur(root.value)} label="in all" title="What its instances requested from these places take in the units (their bodies and optimizing them), summed" />} />;
}

function Requests({ t, compile }: { t: TemplateRow; compile: number }) {
  const root = useBuiltTree("requests", "", `template:${t.template}`);
  if (!root || root.value === 0) return null;
  root.unitCount = t.units;
  return (
    <Section
      title="What its instances request"
      aside={
        <span className="head-value" title="The instances of other templates its instances request first, and all they request in turn (an instance of it in another of it is that one's): the time parsing them (in part estimated from samples) and optimizing those that are functions, summed over units; not its own time">
          {dur(root.value)}
        </span>
      }
    >
      <Tree
        root={root}
        fill={false}
        initiallyOpen={(n) => n === root || n.parent === root}
        facts={
          <>
            <Fact value={dur(phaseTime(root, "parsing"))} label="parsing" title="Of it, parsing: instantiating, in part estimated from samples" />
            <Fact value={dur(phaseTime(root, "optimization"))} label="optimization" title="Of it, optimizing the instances that are functions" />
            <Fact value={pct(root.value, compile)} label="of compile" title="Of the wall time of all units" />
          </>
        }
      />
    </Section>
  );
}

interface CodeRow {
  function: string;
  name: string;
  insns: number;
  units: number;
  copies: number;
  inlined_insns: number;
}

interface InlinedRow {
  template: string;
  name: string;
  is_template: boolean;
  insns: number;
  copies: number;
  functions: number;
  function: string;
}

/** What its instances that are functions were compiled to: what their code is made of, or each one's. */
function Code({ template }: { template: string }) {
  const [byInstance, setByInstanceState] = useState(() => query().get("code") === "instances");
  const setByInstance = (b: boolean) => {
    setByInstanceState(b);
    setQuery({ code: b ? "instances" : null });
  };
  const fns = useNamed<CodeRow>("template_code", { template });
  const inlined = useNamed<InlinedRow>("template_inlined", { template });
  if (!fns || !inlined || fns.length === 0) return null;
  const sum = (of: (c: CodeRow) => number) => fns.reduce((a, f) => a + of(f), 0);
  const [insns, copies, inlinedElsewhere] = [sum((c) => c.insns), sum((c) => c.copies), sum((c) => c.inlined_insns)];
  const ofInlined = inlined.reduce((a, r) => a + r.insns, 0);
  if (insns + inlinedElsewhere === 0) return null;
  const parts: InlinedRow[] = [{ template: "", name: "their own", is_template: false, insns: insns - ofInlined, copies: 0, functions: 0, function: "" }, ...inlined];
  return (
    <Section
      title="Its code"
      aside={
        <>
          <span className="head-value" title="What GCC compiled its instances to, but debug instructions, summed over the units that did; with what was inlined into them, which their optimization took the time of">
            {count(insns)} instructions
          </span>
          <nav className="modes" aria-label="Show the code by">
            <button className={byInstance ? undefined : "active"} onClick={() => setByInstance(false)} title="What their code is made of: their own, and what was inlined into them">
              Made of
            </button>
            <button className={byInstance ? "active" : undefined} onClick={() => setByInstance(true)} title="Each instance's code">
              By instance
            </button>
          </nav>
        </>
      }
    >
      <SelectionBar name="all instances">
        <Fact value={fns.length} label={fns.length === 1 ? "instance" : "instances"} title="Its instances that are functions some unit compiled" />
        <Fact value={count(insns - ofInlined)} label="of their own" title="Their instructions that are of no function inlined into them" />
        <Fact value={count(ofInlined)} label="inlined into them" title="Their instructions that are of functions inlined into them" />
        {copies > 0 && <Fact value={`${count(copies)}× · ${count(inlinedElsewhere)}`} label="inlined elsewhere" title="Copies of their bodies that inlining left in other functions, and their instructions: those functions' optimization took the time of them" />}
      </SelectionBar>
      {byInstance ? (
        <Table<CodeRow>
          rows={fns}
          rowKey={(f) => f.function}
          href={(f) => `#/functions/${f.function}`}
          noun="instances"
          sort="code"
          limit={12}
          columns={[
            { id: "name", label: "Instance", value: (f) => f.name, render: (f) => <span className="mono"><CppName parts={functionParts(f.name)} /></span> },
            {
              id: "code", label: "Instructions", num: true, bar: true,
              title: "What GCC compiled it to, summed over units: its own (solid), and the copies inlining left of it in other functions (hatched), which are in those functions' instructions as well",
              value: (f) => f.insns + f.inlined_insns,
              parts: (f) => [{ value: f.insns, tone: "optimization" }, { value: f.inlined_insns, tone: "optimization", hatched: true }],
              render: (f) => count(f.insns + f.inlined_insns),
            },
            { id: "own", label: "Its own", num: true, width: "100px", title: "The instructions it was compiled to, summed over the units that compiled it", value: (f) => f.insns, render: (f) => (f.insns ? count(f.insns) : "–") },
            { id: "units", label: "Units", num: true, width: "70px", title: "Units that compiled it", value: (f) => f.units, render: (f) => f.units || "–" },
            { id: "copies", label: "Copies", num: true, width: "80px", title: "Copies of it that inlining left in other functions", value: (f) => f.copies, render: (f) => (f.copies ? count(f.copies) : "–") },
          ]}
        />
      ) : (
        <Table<InlinedRow>
          rows={parts}
          rowKey={(r) => r.template || "own"}
          href={(r) => (!r.template ? undefined : r.is_template ? `#/templates/${r.template}` : r.functions === 1 ? `#/functions/${r.function}` : undefined)}
          noun="parts"
          sort="insns"
          limit={8}
          columns={[
            {
              id: "name", label: "Part", value: (r) => r.name,
              render: (r) => (r.template ? <span className="mono"><CppName parts={functionParts(r.name)} /></span> : <span className="muted" title="What is of no function inlined into them">{r.name}</span>),
            },
            { id: "insns", label: "Instructions", num: true, bar: true, tone: "optimization", value: (r) => r.insns, render: (r) => count(r.insns) },
            { id: "copies", label: "Copies", num: true, width: "80px", title: "Copies inlining left in its instances", value: (r) => r.copies, render: (r) => (r.copies ? count(r.copies) : "–") },
            { id: "fns", label: "Functions", num: true, width: "90px", title: "Its functions (instances) inlined", value: (r) => r.functions, render: (r) => r.functions || "–" },
          ]}
        />
      )}
    </Section>
  );
}
