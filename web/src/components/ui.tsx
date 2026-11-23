// SPDX-License-Identifier: Apache-2.0

import type { ReactNode } from "react";
import { dur, pct } from "../format";

export function Section({ title, note, children, aside }: { title: string; note?: ReactNode; children: ReactNode; aside?: ReactNode }) {
  return (
    <section className="section">
      <div className="section-head">
        <h2>{title}</h2>
        {aside}
      </div>
      {note && <p className="note">{note}</p>}
      {children}
    </section>
  );
}

export function PageHead({ crumbs, title, kind, mono }: { crumbs?: { label: string; href: string }[]; title: ReactNode; kind?: string; mono?: boolean }) {
  return (
    <div className="page-head">
      {crumbs && (
        <nav className="crumbs">
          {crumbs.map((c) => (
            <span key={c.href}>
              <a href={c.href}>{c.label}</a>
              <span className="sep">/</span>
            </span>
          ))}
          {kind && <span className="muted">{kind}</span>}
        </nav>
      )}
      <h1 className={mono ? "mono" : ""}>{title}</h1>
    </div>
  );
}

export const PHASE_COLOR: Record<string, string> = {
  setup: "var(--ph-other)",
  frontend: "var(--ph-front)",
  lowering: "var(--ph-lower)",
  ipa: "var(--ph-ipa)",
  late_ipa: "var(--ph-ipa2)",
  optimize_codegen: "var(--ph-opt)",
  output: "var(--ph-out)",
  finish: "var(--ph-other)",
};

export const PHASE_DESC: Record<string, string> = {
  setup: "compiler start-up",
  frontend: "preprocessing, parsing, template instantiation",
  lowering: "gimplification and lowering",
  ipa: "early optimizations, interprocedural analysis",
  late_ipa: "late interprocedural passes",
  optimize_codegen: "optimization and code generation per function",
  output: "assembly and debug info output",
  finish: "shutdown",
};

/** One bar split by phase, and a table of the phases. */
export function Phases({ names, values, total, totalLabel }: { names: string[]; values: number[]; total: number; totalLabel: string }) {
  const rows = names.map((n, i) => ({ n, v: values[i] })).filter((r) => r.v > 0);
  return (
    <div className="phases">
      <div className="stack">
        {rows.map((r) => (
          <span key={r.n} style={{ width: `${(r.v * 100) / Math.max(total, 1)}%`, background: PHASE_COLOR[r.n] }} title={`${r.n}: ${dur(r.v)}`} />
        ))}
      </div>
      <table className="phase-table">
        <tbody>
          {rows.map((r) => (
            <tr key={r.n}>
              <td>
                <i style={{ background: PHASE_COLOR[r.n] }} />
                <span className="mono">{r.n}</span>
              </td>
              <td className="muted">{PHASE_DESC[r.n]}</td>
              <td className="num">{dur(r.v)}</td>
              <td className="num muted" title={`Share of ${totalLabel}`}>{pct(r.v, total)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
