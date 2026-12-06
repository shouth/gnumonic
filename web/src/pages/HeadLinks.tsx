// SPDX-License-Identifier: Apache-2.0
//
// The top right of a page's head, the same on every page: from left to right,
// which units it is of (a choice, where it can be of one), the data it is part
// of (each by the kind of page it leads to, in one order), and its source.

import { useEffect, useRef, useState } from "react";
import { Icon } from "../components/ui";
import { served } from "../db/api";

/** Where a file's source is shown, in a unit or all (''), at a line. */
export function sourceHref(file: string, unit = "", line?: number): string {
  return (unit ? `#/sources/${file}/units/${unit}` : `#/sources/${file}`) + (line ? `?line=${line}` : "");
}

/** The kinds of page data can lead to, in the order they are shown. */
const KINDS = ["Unit", "Header", "Template", "Function", "Pass"] as const;
export type DataKind = (typeof KINDS)[number];

/** A page of data this one is of: one, or several to choose from. */
export interface DataLink {
  kind: DataKind;
  to: { href: string; name: string }[];
}

export interface Scope {
  /** The unit chosen, or '' for all. */
  unit: string;
  units: { unit: string; name: string }[];
  /** Where choosing a unit ('' all) leads. */
  href: (unit: string) => string;
}

export interface Located {
  file: string;
  path: string;
  unit?: string;
  line?: number;
}

export function HeadLinks({ scope, data = [], source }: { scope?: Scope; data?: DataLink[]; source?: Located }) {
  const shown = KINDS.flatMap((k) => data.filter((d) => d.kind === k && d.to.length > 0));
  if (!scope && shown.length === 0 && !source) return null;
  return (
    <nav className="page-links" aria-label="Of it">
      {scope && scope.units.length > 1 && <ScopePicker scope={scope} />}
      {shown.map((d) => (d.to.length === 1 ? <a key={d.kind} href={d.to[0].href} title={d.to[0].name}>{d.kind}</a> : <Menu key={d.kind} link={d} />))}
      {source && <SourceLink {...source} />}
    </nav>
  );
}

/** The source where it is. A report in one file has no sources: it is shown, but leads nowhere. */
function SourceLink({ file, path, unit = "", line }: Located) {
  const where = line ? `${path} at line ${line}` : path;
  return served() ? (
    <a href={sourceHref(file, unit, line)} title={`Open ${where}` + (unit ? ", as this unit read it" : "")}>
      Source
    </a>
  ) : (
    <span className="off" title={`${where}: gnumonic serve shows the sources; this report in one file has none`}>
      Source
    </span>
  );
}

/** A popover open, closed by a click outside of `box` or Escape. */
function usePopover() {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => !box.current?.contains(e.target as globalThis.Node) && setOpen(false);
    const key = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", key);
    };
  }, [open]);
  return { open, setOpen, box };
}

/** Which units the page is of: all, or one, chosen from a list; a long one is searched. */
function ScopePicker({ scope }: { scope: Scope }) {
  const { open, setOpen, box } = usePopover();
  const [q, setQ] = useState("");
  const [at, setAt] = useState(0);
  const all = { unit: "", name: `All ${scope.units.length} units` };
  const items = [all, ...scope.units.filter((u) => u.name.toLowerCase().includes(q.toLowerCase()))];
  const chosen = scope.units.find((u) => u.unit === scope.unit) ?? all;
  const pick = (unit: string) => {
    setOpen(false);
    location.hash = scope.href(unit);
  };
  const toggle = () => {
    setQ("");
    setAt(Math.max(0, items.findIndex((i) => i.unit === scope.unit)));
    setOpen(!open);
  };
  const keys = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") setAt((i) => Math.min(i + 1, items.length - 1));
    else if (e.key === "ArrowUp") setAt((i) => Math.max(i - 1, 0));
    else if (e.key === "Enter" && items[at]) pick(items[at].unit);
    else return;
    e.preventDefault();
  };
  return (
    <div className="menu scope" ref={box} onKeyDown={open ? keys : undefined}>
      <button className="page-scope" onClick={toggle} aria-expanded={open} aria-haspopup="listbox" title="Which units it is shown of">
        <span className={chosen.unit ? "mono" : undefined}>{chosen.name}</span>
        <Icon name="down" />
      </button>
      {open && (
        <div className="menu-pop">
          {scope.units.length > 8 && (
            <input
              autoFocus
              className="menu-search"
              placeholder="Find a unit…"
              value={q}
              onChange={(e) => {
                setQ(e.target.value);
                setAt(0);
              }}
            />
          )}
          <ul role="listbox" aria-label="Units">
            {items.map((u, i) => (
              <li key={u.unit} role="option" aria-selected={u.unit === scope.unit} className={(i === at ? "at" : "") + (u.unit === scope.unit ? " chosen" : "")} onMouseEnter={() => setAt(i)} onClick={() => pick(u.unit)}>
                <span className={u.unit ? "mono" : undefined}>{u.name}</span>
              </li>
            ))}
            {items.length === 1 && q && <li className="none muted">No unit has that in its name</li>}
          </ul>
        </div>
      )}
    </div>
  );
}

/** Several pages of a kind, to choose one from. */
function Menu({ link }: { link: DataLink }) {
  const { open, setOpen, box } = usePopover();
  return (
    <div className="menu" ref={box}>
      <button onClick={() => setOpen(!open)} aria-expanded={open} aria-haspopup="menu">
        {link.kind} ({link.to.length}) <Icon name="down" />
      </button>
      {open && (
        <ul role="menu">
          {link.to.map((t) => (
            <li key={t.href} role="none">
              <a role="menuitem" className="mono" href={t.href} onClick={() => setOpen(false)}>
                {t.name}
              </a>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
