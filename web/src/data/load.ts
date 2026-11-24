// SPDX-License-Identifier: Apache-2.0

import type { View } from "./types";

function check(view: View): View {
  if (view.schema !== "gnumonic.view/2") throw new Error(`the data is of another version (${view.schema})`);
  return view;
}

/** Reads the embedded data (gzip, base64), or /view.json in development. */
export async function loadView(): Promise<View> {
  const text = document.getElementById("gnumonic-data")?.textContent?.trim() ?? "";
  // Still the placeholder (base64 has no "_"), as in development.
  if (text === "" || text.startsWith("_")) {
    if (import.meta.env.DEV) {
      const res = await fetch("/view.json");
      if (!res.ok) throw new Error(`/view.json: ${res.status}`);
      return check(await res.json());
    }
    throw new Error("the report has no data");
  }
  const raw = Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
  const stream = new Blob([raw]).stream().pipeThrough(new DecompressionStream("gzip"));
  return check(JSON.parse(await new Response(stream).text()));
}
