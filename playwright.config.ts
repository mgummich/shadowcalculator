import { defineConfig } from "@playwright/test";

/**
 * Port is env-overridable so two concurrent runs on one machine can be isolated.
 * They share port 4173 otherwise, and the second run's webServer teardown kills
 * the server the first is still using — which surfaces as `net::ERR_CONNECTION_REFUSED`
 * at `page.goto` in whichever tests were in flight, reading like an app defect.
 */
const PORT = process.env["OPENSUN_E2E_PORT"] ?? "4173";

export default defineConfig({
  testDir: "e2e",
  outputDir: "artifacts/.playwright",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: [["list"]],
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    viewport: { width: 1280, height: 800 },
    deviceScaleFactor: 1,
    // Deterministic rendering: same locale/timezone on every machine.
    locale: "en-GB",
    timezoneId: "UTC",
    // locale alone does NOT pin how Chromium renders <input type="datetime-local">;
    // it follows the browser UI language, which --lang sets.
    launchOptions: { args: ["--lang=en-GB"] },
  },
  webServer: {
    command: `npm run build -w @opensun/web && npm run preview -w @opensun/web -- --port ${PORT}`,
    url: `http://127.0.0.1:${PORT}`,
    // Opt-in only: a leftover preview server would otherwise test a stale bundle.
    reuseExistingServer: process.env["OPENSUN_E2E_REUSE_SERVER"] === "1",
    timeout: 120_000,
  },
});
