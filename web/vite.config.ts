// SPDX-License-Identifier: Apache-2.0
//
// In development, the page asks a running `gnumonic serve` (GNUMONIC_SERVE,
// by default http://127.0.0.1:8080) what it shows, as when served. The
// production build is one HTML file with a placeholder that the CLI replaces:
// with a mark that it is served, or with the answers it bakes into it.

import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { viteSingleFile } from "vite-plugin-singlefile";

const SERVE = process.env.GNUMONIC_SERVE ?? "http://127.0.0.1:8080";

/** The page in development, told that it is served. */
function served(): Plugin {
  return {
    name: "gnumonic-served",
    apply: "serve",
    transformIndexHtml: (html) => html.replace("<!--GNUMONIC_DATA-->", () => '<meta name="gnumonic-serve" content="1">'),
  };
}

export default defineConfig({
  plugins: [react(), served(), viteSingleFile()],
  // gnumonic serve answers to its own name only.
  server: { proxy: { "/api": { target: SERVE, changeOrigin: true } } },
  build: { outDir: process.env.GNUMONIC_PAGE_DIR ? `${process.env.GNUMONIC_PAGE_DIR}/web` : "dist", emptyOutDir: true, modulePreload: false },
});
