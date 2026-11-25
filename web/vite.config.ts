// SPDX-License-Identifier: Apache-2.0
//
// In development, the page reads the view data from GNUMONIC_VIEW (a JSON file,
// gnumonic.view/3), served at /view.json. The production build is one HTML file
// with a placeholder that the CLI replaces with the embedded data.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { viteSingleFile } from "vite-plugin-singlefile";

function devView(): Plugin {
  const file = resolve(process.env.GNUMONIC_VIEW ?? "dev-data/view.json");
  return {
    name: "gnumonic-dev-view",
    apply: "serve",
    configureServer(server) {
      server.middlewares.use("/view.json", (_req, res) => {
        res.setHeader("Content-Type", "application/json");
        res.end(readFileSync(file));
      });
    },
  };
}

export default defineConfig({
  plugins: [react(), devView(), viteSingleFile()],
  build: { outDir: process.env.GNUMONIC_PAGE_DIR ? `${process.env.GNUMONIC_PAGE_DIR}/web` : "dist", emptyOutDir: true, modulePreload: false },
});
