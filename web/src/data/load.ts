// SPDX-License-Identifier: Apache-2.0

import { decodeColumns } from "./columns";
import type { FunctionPart, Main, OnDemand, TemplateDetails, UnitDetails, UnitFrontEnd, View, FunctionRequestChunk } from "./types";

const SCHEMA = "gnumonic.view/38";

/** What not every browser has; it takes a small part of the time. */
const { fromBase64 } = Uint8Array as { fromBase64?: (text: string) => Uint8Array<ArrayBuffer> };

function decode(base64: string): Uint8Array<ArrayBuffer> {
  if (fromBase64) return fromBase64.call(Uint8Array, base64);
  const text = atob(base64);
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
  return bytes;
}

/**
 * The report's id when its parts are in files of their own (data/<name>.js, each calling gnumonicPart), as in a
 * report directory; otherwise they are in the page.
 */
const reportId = () => document.querySelector<HTMLMetaElement>('meta[name="gnumonic-data"]')?.content;

/** Parts being loaded from their files. */
const loading = new Map<string, { resolve: (data: string) => void; reject: (e: Error) => void }>();

/** What each part's file calls. */
function partLoaded(id: string, name: string, data: string) {
  const waiting = loading.get(name);
  if (!waiting) return;
  loading.delete(name);
  if (id === reportId()) waiting.resolve(data);
  else waiting.reject(new Error(`the data (${name}) is of another report: was the report written again while open?`));
}

/** A part's data (gzip, base64), from the page or from its file. */
function source(name: string): Promise<string> {
  if (reportId() === undefined) {
    const element = document.getElementById("gnumonic-" + name);
    if (!element) return Promise.reject(new Error(`the report has no data (${name})`));
    const text = element.textContent ?? "";
    // It is not read again.
    element.remove();
    return Promise.resolve(text);
  }
  (window as unknown as { gnumonicPart: typeof partLoaded }).gnumonicPart = partLoaded;
  return new Promise((resolve, reject) => {
    loading.set(name, { resolve, reject });
    const script = document.createElement("script");
    script.src = `data/${name}.js`;
    script.onload = () => {
      script.remove();
      if (loading.delete(name)) reject(new Error(`data/${name}.js does not have the data`));
    };
    script.onerror = () => {
      script.remove();
      loading.delete(name);
      reject(new Error(`cannot read data/${name}.js beside the page`));
    };
    document.head.append(script);
  });
}

/** Reads a part of the view data. */
async function part<T>(name: string): Promise<T> {
  const stream = new Blob([decode(await source(name))]).stream().pipeThrough(new DecompressionStream("gzip"));
  // Its columns as types.ts has them: some are coded in the data (columns.ts).
  return decodeColumns(JSON.parse(await new Response(stream).text()) as T);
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

export const loadTemplate = (row: number) => part<TemplateDetails>(`template-${row}`);

/** A unit's details, with its front end, made apart. */
export const loadUnit = async (unit: number): Promise<UnitDetails> => {
  const [details, frontEnd] = await Promise.all([part<UnitDetails>(`unit-${unit}`), part<UnitFrontEnd | null>(`unit-front-${unit}`)]);
  return { ...details, front_end: frontEnd };
};

export const loadRequests = (chunk: number) => part<FunctionRequestChunk>(`requests-${chunk}`);

export const loadOnDemand = <K extends keyof OnDemand>(name: K) => part<OnDemand[K]>(name);
