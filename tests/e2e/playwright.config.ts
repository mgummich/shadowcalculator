import path from "node:path";
import { defineConfig } from "@playwright/test";

const PORT = process.env["OPENSUN_E2E_PORT"] ?? "4173";
const REPO_ROOT = path.resolve(import.meta.dirname, "..", "..");

export default defineConfig({
  testDir: ".",
  outputDir: "../../artifacts/.playwright",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: [["list"]],
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    viewport: { width: 1280, height: 800 },
    deviceScaleFactor: 1,
    locale: "en-GB",
    timezoneId: "UTC",
    launchOptions: { args: ["--lang=en-GB"] },
  },
  webServer: {
    command: `cargo xtask build-web && cargo xtask serve --port ${PORT}`,
    cwd: REPO_ROOT,
    url: `http://127.0.0.1:${PORT}`,
    reuseExistingServer: process.env["OPENSUN_E2E_REUSE_SERVER"] === "1",
    timeout: 180_000,
  },
});
