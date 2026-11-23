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

/**
 * A page's title. A detail page's (one with a kind) is always three lines of
 * the same height: what kind of thing it is, the title on one line (in full
 * on hover), and one line about it (possibly empty).
 */
export function PageHead({ title, kind, mono, sub }: { title: ReactNode; kind?: string; mono?: boolean; sub?: ReactNode }) {
  if (!kind) {
    return (
      <div className="page-head">
        <h1 className={mono ? "mono" : ""}>{title}</h1>
      </div>
    );
  }
  return (
    <div className="page-head detail">
      <div className="page-kind">{kind}</div>
      <h1 className={mono ? "mono" : ""} title={typeof title === "string" ? title : undefined}>
        {title}
      </h1>
      <div className="page-sub">{sub}</div>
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

/** A path that gives up its directories first when there is no room. */
export function Path({ path }: { path: string }) {
  const at = path.lastIndexOf("/") + 1;
  return (
    <span className="path">
      <span className="path-dir">{path.slice(0, at)}</span>
      <span>{path.slice(at)}</span>
    </span>
  );
}
