// SPDX-License-Identifier: Apache-2.0

import { baked } from "../db/api";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { PLACEHOLDER, prettyName, reservedParts } from "../names";
import { clampTail, type NameParts } from "../format";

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

const ICONS = {
  /** A function's body. */
  body: "M4.5 1.5C3 1.5 3.5 5 2 6c1.5 1 1 4.5 2.5 4.5M7.5 1.5C9 1.5 8.5 5 10 6c-1.5 1-1 4.5-2.5 4.5",
  /** What a line requests. */
  requests: "M1.5 6h7.5M6.5 3 9.5 6 6.5 9",
  /** An #include. */
  include: "M4.5 1.5 3.5 10.5M8.5 1.5l-1 9M2 4.5h8.5M1.5 7.5H10",
  /** A list. */
  list: "M4 3h6.5M4 6h6.5M4 9h6.5M1.5 3h.01M1.5 6h.01M1.5 9h.01",
  info: "M6 1.25a4.75 4.75 0 1 0 0 9.5 4.75 4.75 0 1 0 0-9.5M6 5.5v3M6 3.6v.1", chevron: "M4 2.5 7.5 6 4 9.5", close: "M3 3 9 9M9 3 3 9", up: "M3 7.5 6 4.5 9 7.5", down: "M3 4.5 6 7.5 9 4.5" };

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
/**
 * The head of a page: of a page of data, its kind, title and what tells it more (sub); at its top right, `links` to the
 * other side, the same on every page: from data to its source, from a source to its data.
 */
export function PageHead({ title, kind, mono, sub, links }: { title: ReactNode; kind?: string; mono?: boolean; sub?: ReactNode; links?: ReactNode }) {
  if (!kind) {
    return (
      <div className="page-head">
        <h1 className={mono ? "mono" : ""}>{title}</h1>
      </div>
    );
  }
  return (
    <div className={"page-head detail" + (links ? " with-links" : "")}>
      {links}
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
      {/* A report in one file keeps the largest of each kind. */}
      <PageHead title={baked() ? "Not in this report" : "Not found"} />
      <p>
        <a href="#/">Back to the overview</a>
      </p>
    </div>
  );
}

/** A name that gives up what is around it first when there is no room. */
export function Name({ parts }: { parts: NameParts }) {
  const [pre, core, post] = parts;
  // What tells a unit apart (" [-Wall -Wextra ...]") can be all its options: shown cut, whole on hover.
  const bracket = post.startsWith(" [") && post.endsWith("]") ? post.slice(2, -1) : null;
  const shown = bracket !== null ? ` [${clampTail(bracket)}]` : post;
  return (
    <span className="nm">
      {pre && <span className="nm-pre">{pre}</span>}
      <span className="nm-core">{core}</span>
      {post && (
        <span className="nm-post" title={shown !== post ? bracket ?? undefined : undefined}>
          {shown}
        </span>
      )}
    </span>
  );
}

/** Text with the names the standard reserves for the implementation shown fainter. */
function Reserved({ text }: { text: string }) {
  return (
    <>
      {reservedParts(text).map((p, i) => (p.reserved ? <span key={i} className="nm-reserved">{p.text}</span> : p.text))}
    </>
  );
}

/**
 * A C++ name, as `Name` shows it but with the implementation's reserved names fainter; on hover, laid out on lines,
 * with what comes again written once, and as GCC tells it. `full` is the whole name when `parts` are of a
 * shortened one.
 */
export function CppName({ parts, full }: { parts: NameParts; full?: string }) {
  const [pre, core, post] = parts;
  const name = full ?? pre + core + post;
  const at = useRef<HTMLSpanElement>(null);
  const [shown, setShown] = useState<DOMRect | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const later = (f: () => void, ms: number) => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(f, ms);
  };
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const open = () => later(() => at.current && setShown(at.current.getBoundingClientRect()), 400);
  const close = () => later(() => setShown(null), 150);
  return (
    <span className="nm" ref={at} onMouseEnter={open} onMouseLeave={close}>
      {pre && <span className="nm-pre"><Reserved text={pre} /></span>}
      <span className="nm-core">{core}</span>
      {post && <span className="nm-post"><Reserved text={post} /></span>}
      {shown && createPortal(<NamePop name={name} at={shown} onEnter={() => window.clearTimeout(timer.current)} onLeave={close} />, document.body)}
    </span>
  );
}

/** A line of a laid-out name: reserved names fainter, short names for what comes again marked. */
function PrettyLine({ line }: { line: string }) {
  const parts: ReactNode[] = [];
  let at = 0;
  for (const m of line.matchAll(PLACEHOLDER)) {
    parts.push(<Reserved key={at} text={line.slice(at, m.index)} />);
    parts.push(<span key={`p${m.index}`} className="nm-placeholder">{m[0].slice(1, -1)}</span>);
    at = m.index + m[0].length;
  }
  parts.push(<Reserved key={at} text={line.slice(at)} />);
  return <div>{parts}</div>;
}

function NamePop({ name, at, onEnter, onLeave }: { name: string; at: DOMRect; onEnter: () => void; onLeave: () => void }) {
  const pretty = prettyName(name);
  // Below the name, or above it near the bottom of the window; within the window's width.
  const below = at.bottom < window.innerHeight * 0.6;
  const left = Math.max(8, Math.min(at.left, window.innerWidth - 620));
  const style = below ? { left, top: at.bottom + 6 } : { left, bottom: window.innerHeight - at.top + 6 };
  return (
    <div className="name-pop" style={style} onMouseEnter={onEnter} onMouseLeave={onLeave} onClick={(e) => e.stopPropagation()}>
      <div className="name-pop-code mono">
        {pretty.lines.map((l, i) => (
          <PrettyLine key={i} line={l} />
        ))}
        {pretty.defs.map((d) => (
          <div key={d.name} className="name-pop-def">
            <span className="muted">where </span>
            <span className="nm-placeholder">{d.name.slice(1, -1)}</span>
            <span className="muted"> = </span>
            {d.lines.map((l, i) => (
              <PrettyLine key={i} line={(i > 0 ? "    " : "") + l} />
            ))}
          </div>
        ))}
      </div>
      <div className="name-pop-raw">
        <span className="muted">As GCC tells it</span>
        <div className="mono">{name}</div>
      </div>
    </div>
  );
}
