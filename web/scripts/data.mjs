// SPDX-License-Identifier: Apache-2.0
//
// Reads the data of a report without a browser, as src/data/load.ts does in one.

import { readFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";

export function readReport(file) {
  const parts = new Map(readFileSync(file, "utf8").matchAll(/<script id="gnumonic-([^"]*)"[^>]*>([^<]*)<\/script>/g).map((x) => [x[1], x[2]]));
  const part = (name) => JSON.parse(gunzipSync(Buffer.from(parts.get(name), "base64")).toString("utf8"));
  const main = part("main");
  const strings = [...Array(main.string_parts).keys()].flatMap((i) => part(`strings-${i}`));
  return { view: { ...main, ...part("functions"), strings }, loadUnit: async (u) => part(`unit-${u}`), loadTemplate: async (t) => part(`template-${t}`), loadRequests: async (c) => part(`requests-${c}`) };
}
