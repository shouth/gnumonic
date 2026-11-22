// SPDX-License-Identifier: Apache-2.0

import type { ReactNode } from "react";
import { dur, pct } from "../format";

/** A row of key numbers; each says what it measures. */
export function Stats({ items }: { items: { label: string; value: ReactNode; note?: ReactNode; title?: string }[] }) {
  return (
    <div className="stats">
      {items.map((s) => (
        <div className="stat" key={s.label} title={s.title}>
          <div className="stat-label">{s.label}</div>
          <div className="stat-value">{s.value}</div>
          {s.note && <div className="stat-note">{s.note}</div>}
        </div>
      ))}
    </div>
  );
}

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

/** The top items of a list, with bars relative to the first. */
export function Ranking({ items, more }: { items: { href: string; label: string; value: number; note?: string }[]; more?: { href: string; label: string } }) {
  const max = Math.max(1, ...items.map((i) => i.value));
  return (
    <div className="ranking">
      {items.map((it) => (
        <a key={it.href} href={it.href} className="rank-row">
          <span className="rank-label mono" title={it.label}>{it.label}</span>
          <span className="rank-bar">
            <span style={{ width: `${(it.value * 100) / max}%` }} />
          </span>
          <span className="rank-value">{dur(it.value)}</span>
          {it.note !== undefined && <span className="rank-note muted">{it.note}</span>}
        </a>
      ))}
      {more && (
        <a className="rank-more" href={more.href}>
          {more.label} →
        </a>
      )}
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
