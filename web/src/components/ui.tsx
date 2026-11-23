// SPDX-License-Identifier: Apache-2.0

import type { ReactNode } from "react";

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
