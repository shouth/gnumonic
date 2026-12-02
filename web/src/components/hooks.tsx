// SPDX-License-Identifier: Apache-2.0
//
// What the charts share: their width, and a tooltip at the pointer; and waiting
// for what a page shows.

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

