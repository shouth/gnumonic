// SPDX-License-Identifier: Apache-2.0

import type { HeaderEntry } from "./data/model";

export function dur(ns: number): string {
  const ms = ns / 1e6;
  if (ms < 1) return ms.toFixed(2) + " ms";
  if (ms < 1000) return ms.toFixed(0) + " ms";
  if (ms < 60000) return (ms / 1000).toFixed(2) + " s";
  const s = Math.round(ms / 1000);
  return Math.floor(s / 60) + "m " + String(s % 60).padStart(2, "0") + "s";
}

/** An estimated time: with no more digits than its samples tell. */
export function estimate(ns: number, samples: number): string {
  const digits = samples >= 2500 ? 3 : samples >= 100 ? 2 : 1;
  const ms = ns / 1e6;
  // toPrecision can go over to exponents, and may round up to the next unit.
  const round = (x: number) => Number(x.toPrecision(digits));
  if (round(ms) < 1000) return `≈ ${round(ms) < 1 ? "< 1" : round(ms)} ms`;
  const s = round(ms / 1000);
  return `≈ ${s.toFixed(Math.max(0, digits - 1 - Math.floor(Math.log10(s))))} s`;
}

export function bytes(n: number): string {
  const mib = n / 1048576;
  return mib >= 1024 ? (mib / 1024).toFixed(1) + " GiB" : mib.toFixed(0) + " MiB";
}

export function size(n: number): string {
  return n >= 1048576 ? (n / 1048576).toFixed(1) + " MiB" : Math.ceil(n / 1024) + " KiB";
}

export function pct(part: number, whole: number): string {
  return whole ? ((part * 100) / whole).toFixed(1) + "%" : "-";
}

const PLURALS: Record<string, string> = { body: "bodies", pass: "passes", "other pass": "other passes", "other function or template": "other functions and templates", "function body": "function bodies" };

/** "1 unit", "2 units". */
export function plural(n: number, what: string): string {
  return `${n} ${n === 1 ? what : PLURALS[what] ?? what + "s"}`;
}

/** A name in three: what comes before what tells it apart, that, and the rest. */
export type NameParts = [string, string, string];

/** "ns::f<int>" as ["ns::", "f", "<int>"]. */
export function functionParts(name: string): NameParts {
  // An instance under its template: its arguments are what tells it apart.
  if (name.startsWith("…")) return ["", name.slice(1), ""];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < name.length; i++) {
    const c = name[i];
    // What follows are the operator's own characters.
    if (depth === 0 && name.startsWith("operator", i) && !/\w/.test(name[i - 1] ?? "")) break;
    if (c === "<" || c === "(" || c === "{" || c === "[") depth++;
    else if (c === ">" || c === ")" || c === "}" || c === "]") depth--;
    else if (c === ":" && name[i + 1] === ":" && depth === 0) {
      start = i + 2;
      i++;
    }
  }
  const rest = name.slice(start);
  const end = rest.startsWith("operator") || rest.startsWith("<") ? -1 : rest.search(/[<(]/);
  return end > 0 ? [name.slice(0, start), rest.slice(0, end), rest.slice(end)] : [name.slice(0, start), rest, ""];
}

/** A path, and what a unit is told apart by: "dir/a.cc [variant]". */
export function pathParts(path: string): NameParts {
  const at = path.indexOf(" [");
  const file = at < 0 ? path : path.slice(0, at);
  const cut = file.lastIndexOf("/") + 1;
  return [file.slice(0, cut), file.slice(cut), at < 0 ? "" : path.slice(at)];
}

/** Collapses template argument lists of long names, as the text report does. */
export function abbreviate(name: string, max = 90): string {
  if (name.length <= max) return name;
  let out = "";
  let depth = 0;
  for (const c of name) {
    if (c === "<") {
      if (depth === 0) out += "<...";
      depth++;
    } else if (c === ">" && depth > 0) {
      depth--;
      if (depth === 0) out += ">";
    } else if (depth === 0) out += c;
  }
  return out.length <= max ? out : out.slice(0, max - 3) + "...";
}
/** A time of which a part is estimated from so many samples: as an estimate when that is most of it. */
export function partlyEstimated(all: number, estimated: number, samples: number): string {
  return estimated * 2 > all ? estimate(all, samples) : dur(all);
}
/** A header's time, as an estimate when mostly estimated from samples. */
export function headerTime(h: HeaderEntry, which: "own" | "total", back = false): string {
  const [estimated, samples] = h.estimated[which];
  const all = h[which] + (back ? h.back[which] : 0);
  return estimated * 2 > all ? estimate(all, samples) : dur(all);
}
