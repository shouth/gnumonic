// SPDX-License-Identifier: Apache-2.0
//
// Where a page is: in the hash of the URL, so that a report works as a file;
// with what it keeps of how it is shown in the hash's query.

import { useEffect, useState } from "react";

/**
 * What a page keeps of how it is shown (a list's search, order, filter): in
 * the query after its path in the hash, so that a link has it. Changing it
 * replaces the URL, not adding to the history.
 */
export function query(): URLSearchParams {
  const hash = typeof location === "undefined" ? "" : location.hash;
  const at = hash.indexOf("?");
  return new URLSearchParams(at < 0 ? "" : hash.slice(at + 1));
}

/** Sets parameters of the query (null or empty removes one; a list sets it again). */
export function setQuery(values: Record<string, string | string[] | null>) {
  if (typeof history === "undefined") return;
  const q = query();
  for (const [key, value] of Object.entries(values)) {
    q.delete(key);
    for (const v of Array.isArray(value) ? value : value ? [value] : []) q.append(key, v);
  }
  const path = location.hash.split("?")[0] || "#/";
  const text = q.toString();
  history.replaceState(history.state, "", text ? `${path}?${text}` : path);
}

/**
 * The page's place: the hash without its query, as it changes. Where a page was scrolled to is kept in the history's
 * entry.
 */
export function useHash(): string {
  const at = () => location.hash.split("?")[0];
  const [page, setPage] = useState(at);
  useEffect(() => {
    // Where the page was scrolled to, kept in the history's entry: going back to it, it is there again, once the
    // page is as long (what it shows is read as it opens); a page newly gone to starts at its top.
    let frame = 0;
    const keep = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => history.replaceState({ ...(history.state ?? {}), pageTop: window.scrollY }, ""));
    };
    const on = () => {
      setPage(at());
      const top = (history.state as { pageTop?: number } | null)?.pageTop ?? 0;
      window.scrollTo(0, 0);
      if (top === 0) return;
      const until = performance.now() + 2000;
      const to = () => {
        if (document.documentElement.scrollHeight - window.innerHeight >= top) window.scrollTo(0, top);
        else if (performance.now() < until) requestAnimationFrame(to);
      };
      requestAnimationFrame(to);
    };
    window.addEventListener("hashchange", on);
    window.addEventListener("scroll", keep, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("hashchange", on);
      window.removeEventListener("scroll", keep);
    };
  }, []);
  return page;
}
