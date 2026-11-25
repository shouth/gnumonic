// SPDX-License-Identifier: Apache-2.0

import type { FunctionPart, Main, UnitDetails, View } from "./types";

const SCHEMA = "gnumonic.view/4";

/** Reads a part of the view data (gzip, base64) from the page. */
async function part<T>(name: string): Promise<T> {
  const element = document.getElementById("gnumonic-" + name);
  if (!element) throw new Error(`the report has no data (${name})`);
  const raw = Uint8Array.from(atob(element.textContent ?? ""), (c) => c.charCodeAt(0));
  const stream = new Blob([raw]).stream().pipeThrough(new DecompressionStream("gzip"));
  const value = JSON.parse(await new Response(stream).text()) as T;
  // It is not read again.
  element.remove();
  return value;
}

async function readView(): Promise<View> {
  const main = await part<Main>("main");
  if (main.schema !== SCHEMA) throw new Error(`the data is of another version (${main.schema})`);
  const functions = await part<FunctionPart>("functions");
  const strings: string[] = [];
  for (let i = 0; i < main.string_parts; i++) {
    for (const s of await part<string[]>(`strings-${i}`)) strings.push(s);
  }
  return { ...main, ...functions, strings };
}

let view: Promise<View> | undefined;

/** What every page needs. */
export const loadView = () => (view ??= readView());

export const loadUnit = (unit: number) => part<UnitDetails>(`unit-${unit}`);
