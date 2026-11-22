// SPDX-License-Identifier: Apache-2.0

export function dur(ns: number): string {
  const ms = ns / 1e6;
  if (ms < 1) return ms.toFixed(2) + " ms";
  if (ms < 1000) return ms.toFixed(0) + " ms";
  if (ms < 60000) return (ms / 1000).toFixed(2) + " s";
  const s = Math.round(ms / 1000);
  return Math.floor(s / 60) + "m " + String(s % 60).padStart(2, "0") + "s";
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

export function basename(p: string): string {
  return p.split("/").pop() ?? p;
}

/** Collapse template argument lists of long names, as the text report does. */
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
