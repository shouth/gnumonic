// SPDX-License-Identifier: Apache-2.0
//
// Zooming a chart along its width only: with Ctrl (or ⌘) and the wheel, or a
// pinch, at the pointer; moving it with the wheel (Shift and the wheel, or a
// sideways swipe, along its width; down it, where it moves that way) or by
// dragging. Over a chart the wheel is the chart's: the page does not scroll.

import { useEffect, useRef, useState, type RefObject } from "react";

/** What of the whole is in view: from where (a part of the whole) and how much larger it is drawn. */
export interface HView {
  from: number;
  scale: number;
}

const WHOLE: HView = { from: 0, scale: 1 };
/** A move of less than this is a click. */
const DRAG = 4;

export interface HZoom {
  view: HView;
  /** Where a part of the whole (0 to 1) is drawn, in pixels from the left. */
  x: (part: number) => number;
  zoom: (by: number, px?: number) => void;
  whole: () => void;
  /** Shows the part from here on, at the same scale. */
  go: (from: number) => void;
}

/**
 * The view of a chart `width` wide in `box`, at most `most` times larger;
 * back to the whole when `of` changes. A drag moves it along its width, and
 * gives `panY` how far it went down, for a chart that moves that way too.
 */
export function useHZoom(box: RefObject<HTMLDivElement | null>, width: number, most: number, of?: unknown, panY?: (dy: number) => void): HZoom {
  const [view, setView] = useState<HView>(WHOLE);
  const fit = (v: HView): HView => {
    const scale = Math.min(most, Math.max(1, v.scale));
    return { scale, from: Math.min(1 - 1 / scale, Math.max(0, v.from)) };
  };
  const zoom = (by: number, px = width / 2) =>
    setView((v) => {
      const at = v.from + px / (width * v.scale);
      const scale = Math.min(most, Math.max(1, v.scale * by));
      return fit({ scale, from: at - px / (width * scale) });
    });
  const pan = (dx: number) => setView((v) => fit({ ...v, from: v.from - dx / (width * v.scale) }));

  useEffect(() => setView(WHOLE), [of]);

  // The wheel: a listener of its own, to keep the page from scrolling while it zooms or moves the chart.
  const now = useRef({ zoom, pan, view, most, panY });
  now.current = { zoom, pan, view, most, panY };
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      const { view, most, panY } = now.current;
      if (e.ctrlKey || e.metaKey) {
        const by = Math.exp(-e.deltaY * 0.004);
        if ((by < 1 && view.scale <= 1) || (by > 1 && view.scale >= most)) return;
        now.current.zoom(by, e.clientX - el.getBoundingClientRect().left);
        return;
      }
      // Shift turns the wheel sideways; a chart that does not move down moves along with it.
      const [dx, dy] = e.shiftKey ? [e.deltaX || e.deltaY, 0] : [e.deltaX, e.deltaY];
      const along = panY ? dx : dx + dy;
      if (along && view.scale > 1) now.current.pan(-along);
      if (panY && dy) panY(-dy);
    };
    // Dragging moves it; a drag is no click.
    let down: { x: number; y: number; last: number; lastY: number; moved: boolean } | null = null;
    const press = (e: PointerEvent) => {
      if (e.button === 0 && !(e.target as Element).closest(".hz-bar, .hz-buttons, .vz-bar")) down = { x: e.clientX, y: e.clientY, last: e.clientX, lastY: e.clientY, moved: false };
    };
    const move = (e: PointerEvent) => {
      if (!down) return;
      if (!down.moved && Math.hypot(e.clientX - down.x, e.clientY - down.y) < DRAG) return;
      down.moved = true;
      now.current.pan(e.clientX - down.last);
      now.current.panY?.(e.clientY - down.lastY);
      down.last = e.clientX;
      down.lastY = e.clientY;
    };
    const up = () => {
      if (down?.moved) {
        const swallow = (c: Event) => {
          c.stopPropagation();
          c.preventDefault();
        };
        el.addEventListener("click", swallow, { capture: true, once: true });
        setTimeout(() => el.removeEventListener("click", swallow, { capture: true }), 0);
      }
      down = null;
    };
    el.addEventListener("wheel", wheel, { passive: false });
    el.addEventListener("pointerdown", press);
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    return () => {
      el.removeEventListener("wheel", wheel);
      el.removeEventListener("pointerdown", press);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  }, [box]);

  return {
    view,
    x: (part) => (part - view.from) * view.scale * width,
    zoom,
    whole: () => setView(WHOLE),
    go: (from) => setView((v) => fit({ ...v, from })),
  };
}

const ICONS = {
  in: "M8 3v10M3 8h10",
  out: "M3 8h10",
  // Ends of a span: all of it in view.
  whole: "M2 4v8M14 4v8M5 8h6",
};

/** Buttons over a chart, at its top right: zoom in, out, and to the whole, which `onWhole` is told of too. */
export function ZoomButtons({ z, onWhole }: { z: HZoom; onWhole?: () => void }) {
  const zoomed = z.view.scale > 1;
  const button = (icon: keyof typeof ICONS, label: string, act: () => void, off = false) => (
    <button onClick={act} title={label} aria-label={label} disabled={off}>
      <svg width="12" height="12" viewBox="0 0 16 16" aria-hidden="true">
        <path d={ICONS[icon]} />
      </svg>
    </button>
  );
  return (
    <div className="hz-buttons" onClick={(e) => e.stopPropagation()}>
      {button("in", "Zoom in (or Ctrl and the wheel, or a pinch)", () => z.zoom(2))}
      {button("out", "Zoom out", () => z.zoom(1 / 2), !zoomed)}
      {button("whole", "All of it", () => {
        z.whole();
        onWhole?.();
      })}
    </div>
  );
}

/** Under a chart, while it is zoomed, where its view is in the whole: a bar to drag, or to click at a place; its room is kept while not. */
export function HScrollbar({ z }: { z: HZoom }) {
  const track = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; from: number } | null>(null);
  const { from, scale } = z.view;
  const zoomed = scale > 1;
  const part = (clientX: number) => {
    const r = track.current!.getBoundingClientRect();
    return (clientX - r.left) / r.width;
  };
  return (
      <div
        ref={track}
        className={"hz-bar" + (zoomed ? "" : " off")}
        onPointerDown={(e) => {
          if (e.button !== 0 || !zoomed) return;
          e.stopPropagation();
          e.currentTarget.setPointerCapture(e.pointerId);
          const at = part(e.clientX);
          // On the track, off the thumb: there first, the place in the middle.
          const start = at < from || at > from + 1 / scale ? at - 1 / scale / 2 : from;
          if (start !== from) z.go(start);
          drag.current = { x: e.clientX, from: start };
        }}
        onPointerMove={(e) => {
          const d = drag.current;
          if (!d) return;
          const r = track.current!.getBoundingClientRect();
          z.go(d.from + (e.clientX - d.x) / r.width);
        }}
        onPointerUp={() => (drag.current = null)}
        onClick={(e) => e.stopPropagation()}
      >
        {zoomed && <div className="hz-thumb" style={{ left: `${from * 100}%`, width: `${100 / scale}%` }} />}
      </div>
  );
}

/** Where the view is down a chart taller than its room: a bar at its right to drag, or to click at a place. */
export function VScrollbar({ top, room, all, go }: { top: number; room: number; all: number; go: (top: number) => void }) {
  const track = useRef<HTMLDivElement>(null);
  const drag = useRef<{ y: number; top: number } | null>(null);
  if (all <= room) return null;
  const k = room / all;
  return (
    <div
      ref={track}
      className="vz-bar"
      style={{ height: room }}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.stopPropagation();
        e.currentTarget.setPointerCapture(e.pointerId);
        const at = (e.clientY - track.current!.getBoundingClientRect().top) / k;
        const start = at < top || at > top + room ? at - room / 2 : top;
        if (start !== top) go(start);
        drag.current = { y: e.clientY, top: start };
      }}
      onPointerMove={(e) => {
        const d = drag.current;
        if (d) go(d.top + (e.clientY - d.y) / k);
      }}
      onPointerUp={() => (drag.current = null)}
      onClick={(e) => e.stopPropagation()}
    >
      <div className="hz-thumb" style={{ top: top * k, height: room * k, left: 1, right: 1, bottom: "auto", minWidth: 0, minHeight: 12 }} />
    </div>
  );
}
