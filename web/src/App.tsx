// SPDX-License-Identifier: Apache-2.0

import { useEffect, useMemo, useState } from "react";
import { buildModel, LINE_CHUNK, TEMPLATE_CHUNKS, type Model, type TemplateEntry } from "./data/model";
import type { OnDemand } from "./data/types";
import { loadOnDemand, loadRequests, loadTemplate, loadUnit, loadView } from "./data/load";
import { WithDetails } from "./components/hooks";
import { Icon } from "./components/ui";
import { dur } from "./format";
import { href, usePage, type Page } from "./route";
import { Overview } from "./pages/Overview";
import { FunctionsPage, HeadersPage, PassesPage, RequestsPage, TemplatesPage, UnitsPage } from "./pages/Lists";
import { FunctionPage, HeaderPage, TemplatePage, UnitPage } from "./pages/Details";
import { PassPage } from "./pages/PassPage";
import { SourcePage } from "./pages/Source";
import { RequestLinePage } from "./pages/RequestLine";

export function App() {
  const [m, setM] = useState<Model | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    loadView()
      .then((v) => setM(buildModel(v, loadUnit, loadTemplate, loadRequests, loadOnDemand)))
      .catch((e) => setError(String(e)));
  }, []);
  if (error) return <div className="splash err">Cannot read the report data: {error}</div>;
  if (!m) return <div className="splash muted">Loading…</div>;
  return <Report m={m} />;
}

// From the build down to what is finer, which is also from the front end to
// optimization: headers and templates, then functions, then passes.
const NAV: { id: Page["page"]; label: string; href: string; owns: Page["page"][] }[] = [
  { id: "overview", label: "Overview", href: href.overview, owns: [] },
  { id: "units", label: "Units", href: href.units, owns: ["unit"] },
  { id: "headers", label: "Headers", href: href.headers, owns: ["header"] },
  { id: "templates", label: "Templates", href: href.templates, owns: ["template"] },
  { id: "requests", label: "Requests", href: href.requests, owns: ["requestLine"] },
  { id: "functions", label: "Functions", href: href.functions, owns: ["function"] },
  { id: "passes", label: "Passes", href: href.passes, owns: [] },
];

export function Report({ m }: { m: Model }) {
  const page = usePage();
  const b = m.view.build;
  const command = b.command.join(" ");
  const scope = b.scope && (b.scope.paths.join(", ") || "everything") + (b.scope.exclude.length ? " without " + b.scope.exclude.join(", ") : "");
  useEffect(() => {
    document.title = "gnumonic: " + (scope ?? command);
  }, [scope, command]);
  const status = !b.exit ? "did not finish" : "code" in b.exit ? (b.exit.code === 0 ? "succeeded" : `failed (exit ${b.exit.code})`) : `killed (signal ${b.exit.signal})`;
  const units = useMemo(() => detailsOf(m, page), [m, page]);
  const parts = useMemo(() => partsOf(m, page), [m, page]);
  const ok = !!b.exit && "code" in b.exit && b.exit.code === 0;

  return (
    <>
      <header className="top">
        <div className="top-inner">
          <a className="brand" href={href.overview}>gnumonic</a>
          <nav className="nav">
            {NAV.map((n) => (
              <a key={n.id} href={n.href} className={n.id === section(m, page) || n.owns.includes(page.page) ? "active" : ""}>
                {n.label}
              </a>
            ))}
          </nav>
          <div className="build-id">
            <span className={"build-status " + (ok ? "muted" : "err")}>
              {status} in {dur(b.wall_ns)}
            </span>
            <span className="build-info" tabIndex={0} aria-label="About the build">
              <Icon name="info" />
              <span className="build-pop" role="tooltip">
                <dl>
                  {scope !== null && (
                    <>
                      <dt>Of</dt>
                      <dd className="mono">{scope}</dd>
                    </>
                  )}
                  <dt>Command</dt>
                  <dd className="mono">{command}</dd>
                  <dt>Project</dt>
                  <dd className="mono">{b.project_root}</dd>
                  <dt>Result</dt>
                  <dd className={ok ? undefined : "err"}>{status} in {dur(b.wall_ns)}</dd>
                  <dt>Compiler runs</dt>
                  <dd>{b.compiler_runs.toLocaleString("en-US")} on {b.cpus} CPUs</dd>
                  {b.compilers.length > 0 && (
                    <>
                      <dt>GCC</dt>
                      <dd>{b.compilers.length === 1 ? b.compilers[0].version : b.compilers.map((c) => `${c.version} (${c.runs.toLocaleString("en-US")} runs)`).join(", ")}</dd>
                    </>
                  )}
                </dl>
              </span>
            </span>
          </div>
        </div>
      </header>
      <main>
        <WithDetails m={m} units={units} template={templateOf(m, page)} fn={functionOf(page)} parts={parts}>
          {() => <Body m={m} page={page} />}
        </WithDetails>
      </main>
    </>
  );
}

/** The tab a page belongs to: a pass page under the unit it is of, a file's source with its times, or the overview. */
function section(m: Model, page: Page): Page["page"] {
  if (page.page === "pass") return page.unit === null ? "passes" : "units";
  if (page.page === "source") {
    const file = m.view.sources.file[page.row];
    return file !== undefined && m.headerMap.has(file) ? "headers" : "units";
  }
  return page.page;
}

/** The units whose details a page shows. */
export function detailsOf(m: Model, page: Page): number[] {
  const of = (units: Iterable<number> | undefined) => [...(units ?? [])];
  switch (page.page) {
    case "unit": return page.unit < m.nUnits ? [page.unit] : [];
    case "pass": return page.unit !== null && page.unit < m.nUnits ? [page.unit] : [];
    case "source": return page.unit !== null && page.unit < m.nUnits ? [page.unit] : [];
    case "function": return of(m.fnMap.get(page.key)?.units.keys());
    default: return [];
  }
}

/** The template whose details a page shows. */
/** The function whose page it is: what it requests is read for it. */
/** The parts only some pages show that a page does. */
export function partsOf(m: Model, page: Page): (keyof OnDemand)[] {
  if (page.page === "pass" && page.unit === null) return page.node < m.view.pass_tree.parent.length ? [`pass-functions-${page.node}`] : [];
  if (page.page === "header") return ["header-trees"];
  if (page.page === "requests") return ["request-lines"];
  if (page.page === "template") return [`template-requests-${page.name % TEMPLATE_CHUNKS}`];
  if (page.page === "requestLine") {
    const part = Math.floor(page.line / LINE_CHUNK);
    return part < m.view.line_tree_parts ? ["request-lines", `line-trees-${part}`] : ["request-lines"];
  }
  if (page.page === "source") {
    if (m.view.sources.kept[page.row] !== "" || page.unit !== null && page.unit >= m.nUnits) return [];
    return page.unit === null ? ["front-end", `source-${page.row}`] : [`source-${page.row}`];
  }
  return [];
}

export function functionOf(page: Page): number | undefined {
  return page.page === "function" ? page.key : undefined;
}

export function templateOf(m: Model, page: Page): TemplateEntry | undefined {
  return page.page === "template" ? m.templateMap.get(page.name) : undefined;
}

function Body({ m, page }: { m: Model; page: Page }) {
  switch (page.page) {
    case "overview": return <Overview m={m} />;
    case "units": return <UnitsPage m={m} />;
    case "functions": return <FunctionsPage m={m} by={page.by} />;
    case "templates": return <TemplatesPage m={m} />;
    case "headers": return <HeadersPage m={m} />;
    case "requests": return <RequestsPage m={m} />;
    case "requestLine": return <RequestLinePage key={page.line} m={m} line={page.line} />;
    case "unit": return <UnitPage key={page.unit} m={m} u={page.unit} />;
    case "function": return <FunctionPage key={page.key} m={m} k={page.key} />;
    case "template": return <TemplatePage key={page.name} m={m} name={page.name} />;
    case "header": return <HeaderPage key={page.file} m={m} file={page.file} />;
    case "passes": return <PassesPage m={m} />;
    case "pass": return <PassPage key={`${page.node}:${page.unit}`} m={m} node={page.node} unit={page.unit} />;
    case "source": return <SourcePage key={`${page.row}:${page.unit}`} m={m} row={page.row} unit={page.unit} />;
  }
}
