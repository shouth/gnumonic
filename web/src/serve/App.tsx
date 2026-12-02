// SPDX-License-Identifier: Apache-2.0
//
// The report as `gnumonic serve` serves it: each page asks the session's
// database for what it shows (db/api.ts). Pages come over from the report
// of view data one by one.

import { useEffect, useState } from "react";
import { named, onMissing } from "../db/api";
import { Icon } from "../components/ui";
import { dur } from "../format";
import { Overview, type BuildRow } from "./Overview";
import { UnitPage } from "./Unit";
import { HeaderPage } from "./Header";
import { FunctionPage } from "./Function";
import { TemplatePage } from "./Template";
import { LinePage } from "./Line";
import { PassPage } from "./Pass";
import { SourcePage } from "./Source";
import { FunctionsPage, HeadersPage, PassesPage, RequestsPage, TemplatesPage, UnitsPage } from "./Lists";

type Page = { page: "overview" | "units" | "headers" | "templates" | "requests" | "functions" | "passes" | "unit" | "header" | "function" | "template" | "line" | "pass" | "source"; line?: number; run?: string; by?: "code"; id?: string };

const PAGES = new Set<Page["page"]>(["units", "headers", "templates", "requests", "functions", "passes"]);

function parse(hash: string): Page {
  const [first, second, ...rest] = hash.replace(/^#\/?/, "").split("?")[0].split("/");
  if (first === "functions" && second === "code") return { page: "functions", by: "code" };
  if (first === "units" && second) return { page: "unit", id: decodeURIComponent(second) };
  if (first === "headers" && second) return { page: "header", id: decodeURIComponent(second) };
  if (first === "functions" && second) return { page: "function", id: decodeURIComponent(second) };
  if (first === "templates" && second) return { page: "template", id: decodeURIComponent(second) };
  if (first === "requests" && second && rest[0]) return { page: "line", id: decodeURIComponent(second), line: Number(rest[0]) };
  if (first === "sources" && second) return { page: "source", id: decodeURIComponent(second), run: rest[0] === "units" ? rest[1] ?? "" : "" };
  if (first === "passes" && second) return { page: "pass", id: decodeURIComponent(second), run: rest[0] === "units" ? rest[1] ?? "" : "" };
  return PAGES.has(first as Page["page"]) ? { page: first as Page["page"] } : { page: "overview" };
}

function usePage(): Page {
  const [page, setPage] = useState(() => parse(location.hash));
  useEffect(() => {
    const on = () => setPage(parse(location.hash));
    addEventListener("hashchange", on);
    return () => removeEventListener("hashchange", on);
  }, []);
  return page;
}

const NAV: { id: Page["page"]; label: string; href: string }[] = [
  { id: "overview", label: "Overview", href: "#/" },
  { id: "units", label: "Units", href: "#/units" },
  { id: "headers", label: "Headers", href: "#/headers" },
  { id: "templates", label: "Templates", href: "#/templates" },
  { id: "requests", label: "Requests", href: "#/requests" },
  { id: "functions", label: "Functions", href: "#/functions" },
  { id: "passes", label: "Passes", href: "#/passes" },
];

/** A note while a page asks for what a report in one file does not have. */
function Missing() {
  const [page, setPage] = useState<string | null>(null);
  useEffect(() => onMissing(() => setPage(location.hash)), []);
  useEffect(() => {
    const on = () => setPage(null);
    addEventListener("hashchange", on);
    return () => removeEventListener("hashchange", on);
  }, []);
  if (page === null || page !== location.hash) return null;
  return (
    <div className="page">
      <p className="note">
        This report keeps the largest of each kind: some of what this page shows is not in it. <span className="mono">gnumonic serve</span> shows all of it.
      </p>
    </div>
  );
}

export function ServeApp() {
  const [build, setBuild] = useState<BuildRow | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    named<BuildRow>("build")
      .then((rows) => setBuild(rows[0]))
      .catch((e) => setError(String(e)));
  }, []);
  const page = usePage();
  if (error) return <div className="splash err">Cannot read the report data: {error}</div>;
  if (!build) return <div className="splash muted">Loading…</div>;
  const command = build.command.join(" ");
  const status = !build.finished
    ? "did not finish"
    : build.exit_signal !== null
      ? `killed (signal ${build.exit_signal})`
      : build.exit_code === 0
        ? "succeeded"
        : `failed (exit ${build.exit_code})`;
  const ok = build.finished && build.exit_code === 0;
  document.title = "gnumonic: " + command;
  return (
    <>
      <header className="top">
        <div className="top-inner">
          <a className="brand" href="#/">gnumonic</a>
          <nav className="nav">
            {NAV.map((n) => (
              <a key={n.id} href={n.href} className={n.id === page.page || (n.id === "units" && page.page === "unit") || (n.id === "headers" && page.page === "header") || (n.id === "functions" && page.page === "function") || (n.id === "templates" && page.page === "template") || (n.id === "requests" && page.page === "line") || (n.id === "passes" && page.page === "pass") ? "active" : ""}>
                {n.label}
              </a>
            ))}
          </nav>
          <div className="build-id">
            <span className={"build-status " + (ok ? "muted" : "err")}>
              {status} in {dur(build.wall_ns)}
            </span>
            <span className="build-info" tabIndex={0} aria-label="About the build">
              <Icon name="info" />
              <span className="build-pop" role="tooltip">
                <dl>
                  <dt>Command</dt>
                  <dd className="mono">{command}</dd>
                  <dt>Project</dt>
                  <dd className="mono">{build.project_root}</dd>
                  <dt>Result</dt>
                  <dd className={ok ? undefined : "err"}>{status} in {dur(build.wall_ns)}</dd>
                  <dt>Compiler runs</dt>
                  <dd>{build.runs.toLocaleString("en-US")} on {build.cpus} CPUs</dd>
                </dl>
              </span>
            </span>
          </div>
        </div>
      </header>
      <main>
        <Missing />
        {page.page === "source" ? (
          <SourcePage key={`${page.id}/${page.run}`} file={page.id!} run={page.run ?? ""} />
        ) : page.page === "line" ? (
          <LinePage key={`${page.id}:${page.line}`} file={page.id!} line={page.line!} compile={build.compile_ns} />
        ) : page.page === "pass" ? (
          <PassPage key={`${page.id}/${page.run}`} pass={page.id!} run={page.run ?? ""} compile={build.compile_ns} />
        ) : page.page === "template" ? (
          <TemplatePage key={page.id} template={page.id!} compile={build.compile_ns} />
        ) : page.page === "function" ? (
          <FunctionPage key={page.id} fn={page.id!} compile={build.compile_ns} />
        ) : page.page === "header" ? (
          <HeaderPage key={page.id} file={page.id!} compile={build.compile_ns} />
        ) : page.page === "unit" ? (
          <UnitPage key={page.id} run={page.id!} wall={build.wall_ns} />
        ) : page.page === "units" ? (
          <UnitsPage wall={build.wall_ns} />
        ) : page.page === "headers" ? (
          <HeadersPage />
        ) : page.page === "templates" ? (
          <TemplatesPage />
        ) : page.page === "requests" ? (
          <RequestsPage />
        ) : page.page === "functions" ? (
          <FunctionsPage key={page.by ?? "time"} by={page.by ?? "time"} />
        ) : page.page === "passes" ? (
          <PassesPage />
        ) : (
          <Overview b={build} />
        )}
      </main>
    </>
  );
}
