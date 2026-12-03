// SPDX-License-Identifier: Apache-2.0
//
// In development (`npm run dev`, scripts/dev.mjs), the page asks a running
// `gnumonic serve` (GNUMONIC_SERVE) what it shows, as when served; or has the
// answers of a report in one file baked in (GNUMONIC_BAKED_REPORT). The
// production build is one HTML file with a placeholder that the CLI replaces:
// with a mark that it is served, or with the answers it bakes into it.

import { readFileSync } from "node:fs";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { viteSingleFile } from "vite-plugin-singlefile";

const SERVE = process.env.GNUMONIC_SERVE;
const BAKED = process.env.GNUMONIC_BAKED_REPORT;

/** In development, the page's data: where to ask, or the answers. */
function devData(): Plugin {
  return {
    name: "gnumonic-dev-data",
    apply: "serve",
    configResolved() {
      if (!SERVE && !BAKED) throw new Error("no data to show: start the page with `npm run dev`");
    },
    transformIndexHtml(html) {
      if (!BAKED) return html.replace("<!--GNUMONIC_DATA-->", () => '<meta name="gnumonic-serve" content="1">');
      // The baked report's answers, and its mark: all but the page around them.
      const report = readFileSync(BAKED, "utf8");
      const answers = report.match(/<meta name="gnumonic-baked"[^>]*>|<script type="application\/octet-stream" data-q="[^"]*">[^<]*<\/script>/g) ?? [];
      return html.replace("<!--GNUMONIC_DATA-->", () => answers.join("\n"));
    },
  };
}

export default defineConfig({
  plugins: [react(), devData(), viteSingleFile()],
  // gnumonic serve answers to its own name only.
  server: SERVE ? { proxy: { "/api": { target: SERVE, changeOrigin: true } } } : {},
  build: { outDir: process.env.GNUMONIC_PAGE_DIR ? `${process.env.GNUMONIC_PAGE_DIR}/web` : "dist", emptyOutDir: true, modulePreload: false },
});
