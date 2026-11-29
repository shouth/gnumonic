// SPDX-License-Identifier: Apache-2.0
//
// In development, the page shows the data of a report, GNUMONIC_REPORT (a
// standalone report or a report directory). The production build is one HTML
// file with a placeholder that the CLI replaces with the data, or with the
// report's id where the data is in files beside it.

import { existsSync, readFileSync, statSync } from "node:fs";
import { resolve } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
// @ts-expect-error: a script of its own, without types.
import { reportParts } from "./scripts/data.mjs";
import { viteSingleFile } from "vite-plugin-singlefile";

function devData(): Plugin {
  // A standalone report has its parts put into the page; a report directory
  // has its id put there and its parts served as files, as when it is opened.
  const report = resolve(process.env.GNUMONIC_REPORT ?? "dev-data/report.html");
  // Looked at when the page is served: scripts that render without it start a server too.
  const directory = () => existsSync(report) && statSync(report).isDirectory();
  return {
    name: "gnumonic-dev-data",
    apply: "serve",
    configureServer(server) {
      if (!directory()) return;
      server.middlewares.use("/data", (req, res, next) => {
        const name = (req.url ?? "").replace(/^\//, "").replace(/\?.*$/, "");
        const file = resolve(report, "data", name);
        if (!/^[\w.-]+\.js$/.test(name) || !existsSync(file)) return next();
        res.setHeader("Content-Type", "text/javascript");
        res.end(readFileSync(file));
      });
    },
    transformIndexHtml(html) {
      if (directory()) {
        const id = /<meta name="gnumonic-data" content="[^"]*">/.exec(readFileSync(resolve(report, "index.html"), "utf8"))?.[0] ?? "";
        return html.replace("<!--GNUMONIC_DATA-->", () => id);
      }
      const parts = reportParts(report);
      const scripts = parts.names().map((name: string) => `<script id="gnumonic-${name}" type="application/octet-stream">${parts.get(name)}</script>`);
      return html.replace("<!--GNUMONIC_DATA-->", () => scripts.join("\n"));
    },
  };
}

export default defineConfig({
  plugins: [react(), devData(), viteSingleFile()],
  build: { outDir: process.env.GNUMONIC_PAGE_DIR ? `${process.env.GNUMONIC_PAGE_DIR}/web` : "dist", emptyOutDir: true, modulePreload: false },
});
