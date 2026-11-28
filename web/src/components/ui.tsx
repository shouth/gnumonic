// SPDX-License-Identifier: Apache-2.0

import { useState, type ReactNode } from "react";
import type { NameParts } from "../format";
import { href } from "../route";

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

/** A section that is closed until its title is clicked. */
export function FoldedSection({ title, children }: { title: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <section className="section">
      <div className="section-head">
        <h2>
          <button className="fold" aria-expanded={open} onClick={() => setOpen(!open)}>
            <Icon name="chevron" className={open ? "open" : ""} /> {title}
          </button>
        </h2>
      </div>
      {open && children}
    </section>
  );
}

/** A number and what it is; exactly, on hover. */
export function Fact({ value, label, title, kind }: { value: string | number; label?: string; title?: string; kind?: string }) {
  return (
    <span className={"im-fact" + (kind ? " " + kind : "")} title={title}>
      <b>{value}</b> {label}
    </span>
  );
}

/** What is selected in a chart: its name and kind, links, and facts about it. */
export function SelectionBar(p: { kind?: string; name: ReactNode; title?: string; mono?: boolean; links?: ReactNode; onClose?: () => void; children: ReactNode }) {
  return (
    <div className="im-bar">
      <div className="im-line">
        {p.kind && <span className="im-kind">{p.kind}</span>}
        <span className={"im-name" + (p.mono ? " mono" : "")} title={p.title}>{p.name}</span>
        {p.onClose && (
          <>
            <span className="im-open">{p.links}</span>
            <button className="im-close" aria-label="Clear the selection" onClick={p.onClose}>
              <Icon name="close" />
            </button>
          </>
        )}
      </div>
      <div className="im-facts">{p.children}</div>
    </div>
  );
}

const ICONS = { info: "M6 1.25a4.75 4.75 0 1 0 0 9.5 4.75 4.75 0 1 0 0-9.5M6 5.5v3M6 3.6v.1", chevron: "M4 2.5 7.5 6 4 9.5", close: "M3 3 9 9M9 3 3 9", up: "M3 7.5 6 4.5 9 7.5", down: "M3 4.5 6 7.5 9 4.5" };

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

export function NotFound() {
  return (
    <div className="page">
      <PageHead title="Not found" />
      <p>
        <a href={href.overview}>Back to the overview</a>
      </p>
    </div>
  );
}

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
