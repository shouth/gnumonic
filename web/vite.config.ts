// SPDX-License-Identifier: Apache-2.0
//
// In development, the page shows the data of a report, GNUMONIC_REPORT. The
// production build is one HTML file with a placeholder that the CLI replaces
// with the embedded data.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { viteSingleFile } from "vite-plugin-singlefile";

function devData(): Plugin {
  const file = resolve(process.env.GNUMONIC_REPORT ?? "dev-data/report.html");
  return {
    name: "gnumonic-dev-data",
    apply: "serve",
    transformIndexHtml(html) {
      const parts = readFileSync(file, "utf8").match(/<script id="gnumonic-[^>]*>[^<]*<\/script>/g) ?? [];
      return html.replace("<!--GNUMONIC_DATA-->", () => parts.join("\n"));
    },
  };
}

export default defineConfig({
  plugins: [react(), devData(), viteSingleFile()],
  build: { outDir: process.env.GNUMONIC_PAGE_DIR ? `${process.env.GNUMONIC_PAGE_DIR}/web` : "dist", emptyOutDir: true, modulePreload: false },
});
