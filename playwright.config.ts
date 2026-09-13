import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "e2e",
  outputDir: "artifacts/.playwright",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: [["list"]],
  use: {
    baseURL: "http://127.0.0.1:4173",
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
    command: "npm run build -w @opensun/web && npm run preview -w @opensun/web",
    url: "http://127.0.0.1:4173",
    // Opt-in only: a leftover preview server would otherwise test a stale bundle.
    reuseExistingServer: process.env["OPENSUN_E2E_REUSE_SERVER"] === "1",
    timeout: 120_000,
  },
});
