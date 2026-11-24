// SPDX-License-Identifier: Apache-2.0

import type { ReactNode } from "react";
import type { NameParts } from "../format";

export function Section({ title, children, aside }: { title: string; children: ReactNode; aside?: ReactNode }) {
  return (
    <section className="section">
      <div className="section-head">
        <h2>{title}</h2>
        {aside}
      </div>
      {children}
    </section>
  );
}

/** A number and what it is; exactly, on hover. `mark` is the part of the bars it is. */
export function Fact({ value, label, title, kind, mark }: { value: string | number; label: string; title?: string; kind?: string; mark?: "own" | "shared" }) {
  return (
    <span className={"im-fact" + (kind ? " " + kind : "")} title={title}>
      {mark && <span className={"mark " + mark} />}
      <b>{value}</b> {label}
    </span>
  );
}

const ICONS = { chevron: "M4 2.5 7.5 6 4 9.5", close: "M3 3 9 9M9 3 3 9", up: "M3 7.5 6 4.5 9 7.5", down: "M3 4.5 6 7.5 9 4.5" };

export function Icon({ name, className = "" }: { name: keyof typeof ICONS; className?: string }) {
  return (
    <svg className={"icon " + className} viewBox="0 0 12 12" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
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

/** A name that gives up what is around it first when there is no room. */
export function Name({ parts }: { parts: NameParts }) {
  const [pre, core, post] = parts;
  return (
    <span className="nm">
      {pre && <span className="nm-pre">{pre}</span>}
      <span className="nm-core">{core}</span>
      {post && <span className="nm-post">{post}</span>}
    </span>
  );
}
