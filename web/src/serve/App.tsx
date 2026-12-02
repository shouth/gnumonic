// SPDX-License-Identifier: Apache-2.0
//
// The report as `gnumonic serve` serves it: each page asks the session's
// database for what it shows (db/api.ts). Pages come over from the report
// of view data one by one.

import { useEffect, useState } from "react";
import { named } from "../db/api";
import { Icon } from "../components/ui";
import { dur } from "../format";
import { Overview, type BuildRow } from "./Overview";

const NAV: { id: string; label: string; href: string }[] = [
  { id: "overview", label: "Overview", href: "#/" },
];

export function ServeApp() {
  const [build, setBuild] = useState<BuildRow | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    named<BuildRow>("build")
      .then((rows) => setBuild(rows[0]))
      .catch((e) => setError(String(e)));
  }, []);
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
              <a key={n.id} href={n.href} className="active">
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
        <Overview b={build} />
      </main>
    </>
  );
}
