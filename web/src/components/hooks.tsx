// SPDX-License-Identifier: Apache-2.0
//
// What the charts share: their width, and a tooltip at the pointer; and waiting
// for what a page shows.

import type { Model, TemplateEntry } from "../data/model";
import type { OnDemand } from "../data/types";
import { useEffect, useRef, useState, type MouseEvent, type ReactNode, type RefObject } from "react";

/** The width of an element, as it changes. */
export function useWidth(initial: number): [RefObject<HTMLDivElement | null>, number] {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(initial);
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [box, width];
}

/** What the pointer is at, and where in an element. */
export function usePointer<T>(box: RefObject<HTMLDivElement | null>) {
  const [at, setAt] = useState<{ of: T; x: number; y: number } | null>(null);
  return {
    at,
    point: (e: MouseEvent, of: T) => {
      const r = box.current!.getBoundingClientRect();
      setAt({ of, x: e.clientX - r.left, y: e.clientY - r.top });
    },
    leave: () => setAt(null),
  };
}

export function Tooltip({ at, width, title, children }: { at: { x: number; y: number }; width: number; title: string; children: ReactNode }) {
  return (
    <div className="tooltip" style={{ left: Math.min(at.x + 12, width - 320), top: at.y + 16 }}>
      <div className="mono strong">{title}</div>
      {children}
    </div>
  );
}

/** Whether parts only some pages show are read; reads them, and shows again when they are. */
export function useParts(m: Model, parts: (keyof OnDemand)[]): boolean {
  const [, setRead] = useState(0);
  const ready = m.hasDetails([], undefined, undefined, parts);
  useEffect(() => {
    if (ready) return;
    let shown = true;
    void m.readDetails([], undefined, undefined, parts).then(() => shown && setRead((n) => n + 1));
    return () => {
      shown = false;
    };
  }, [m, parts, ready]);
  return ready;
}

/** What shows the details of some units and a template, once they are read. */
export function WithDetails({ m, units, template, fn, parts, children }: { m: Model; units: number[]; template: TemplateEntry | undefined; fn?: number; parts?: (keyof OnDemand)[]; children: () => ReactNode }) {
  const [, setRead] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const ready = m.hasDetails(units, template, fn, parts);
  useEffect(() => {
    if (ready) return;
    let shown = true;
    m.readDetails(units, template, fn, parts).then(
      () => shown && setRead((n) => n + 1),
      (e) => shown && setError(String(e)),
    );
    return () => {
      shown = false;
    };
  }, [m, units, template, fn, parts, ready]);
  if (ready) return children();
  return error ? <div className="splash err">Cannot read the report data: {error}</div> : <div className="splash loading muted">Loading…</div>;
}

/** Whether the page is dark, as it changes: for what is drawn with its colors. */
export function useScheme(): boolean {
  const [dark, setDark] = useState(() => typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches);
  useEffect(() => {
    const query = matchMedia("(prefers-color-scheme: dark)");
    const on = () => setDark(query.matches);
    query.addEventListener("change", on);
    return () => query.removeEventListener("change", on);
  }, []);
  return dark;
}
