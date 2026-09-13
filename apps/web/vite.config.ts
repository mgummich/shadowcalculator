import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

/**
 * maplibre-gl's LICENSE.txt carries appended attribution blocks for mapbox-gl-js,
 * glfx.js and d3-color, so it must ship verbatim with the bundle — the bare BSD
 * template is not sufficient. Read from the installed package, never a stale copy.
 */
const LICENSE_PATH = path.join(
  path.dirname(createRequire(import.meta.url).resolve("maplibre-gl/package.json")),
  "LICENSE.txt",
);
const LICENSE_URL = "/licenses/maplibre-gl-LICENSE.txt";

export default defineConfig({
  // Relative base so the bundle works from a GitHub Pages project subpath as well as /.
  base: "./",
  plugins: [
    react(),
    {
      name: "opensun-ship-licenses",
      generateBundle() {
        this.emitFile({
          type: "asset",
          fileName: LICENSE_URL.slice(1),
          source: readFileSync(LICENSE_PATH, "utf8"),
        });
      },
      configureServer(server) {
        server.middlewares.use(LICENSE_URL, (_req, res) => {
          res.setHeader("content-type", "text/plain; charset=utf-8");
          res.end(readFileSync(LICENSE_PATH, "utf8"));
        });
      },
    },
  ],
  server: { host: "127.0.0.1", port: 5173, strictPort: true },
  preview: { host: "127.0.0.1", port: 4173, strictPort: true },
});
