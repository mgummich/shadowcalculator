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
  },
  webServer: {
    command: "npm run build -w @opensun/web && npm run preview -w @opensun/web",
    url: "http://127.0.0.1:4173",
    reuseExistingServer: !process.env["CI"],
    timeout: 120_000,
  },
});
