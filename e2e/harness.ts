import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
import { expect, type Page } from "@playwright/test";

const ARTIFACTS = path.resolve(import.meta.dirname, "..", "artifacts");

/** URL param contract — see docs/DEVELOPMENT.md. */
export type Scene = {
  /** Frozen instant, ISO-8601 UTC. */
  t: string;
  lat?: number;
  lon?: number;
  zoom?: number;
  /** Named reference scene id, reserved for when scenes exist. */
  scene?: string;
};

export function sceneUrl(scene: Scene): string {
  const params = new URLSearchParams({ t: scene.t });
  for (const key of ["lat", "lon", "zoom", "scene"] as const) {
    const value = scene[key];
    if (value !== undefined) params.set(key, String(value));
  }
  return `/?${params.toString()}`;
}

type Collected = Awaited<ReturnType<Window["__opensun"]["collect"]>>;

export type Artifacts = Collected & {
  scenario: string;
  url: string;
  consoleErrors: string[];
  pageErrors: string[];
};

/**
 * Loads a scenario, waits for a painted map, samples fps for real, writes
 * artifacts/<name>/{screenshot.png,diagnostics.json} and fails on any console
 * error or uncaught rejection.
 */
export async function runScenario(
  page: Page,
  name: string,
  scene: Scene,
  act?: (page: Page) => Promise<void>,
): Promise<Artifacts> {
  const consoleErrors: string[] = [];
  const pageErrors: string[] = [];
  page.on("console", (msg) => {
    if (msg.type() === "error") consoleErrors.push(msg.text());
  });
  page.on("pageerror", (err) => pageErrors.push(`${err.name}: ${err.message}`));

  const url = sceneUrl(scene);
  await page.goto(url);
  await page.waitForFunction(() => window.__opensun.collect(0).then((d) => d.map.loaded), null, {
    timeout: 30_000,
  });
  await page.waitForLoadState("networkidle");
  if (act) await act(page);

  const dir = path.join(ARTIFACTS, name);
  await mkdir(dir, { recursive: true });
  await page.screenshot({ path: path.join(dir, "screenshot.png") });

  const collected = await page.evaluate(() => window.__opensun.collect(1000));
  const artifacts: Artifacts = { scenario: name, url, ...collected, consoleErrors, pageErrors };
  await writeFile(path.join(dir, "diagnostics.json"), `${JSON.stringify(artifacts, null, 2)}\n`);

  expect(consoleErrors, "console errors").toEqual([]);
  expect(pageErrors, "uncaught page errors").toEqual([]);
  expect(collected.errors, "window error events").toEqual([]);
  expect(collected.unhandledRejections, "unhandled rejections").toEqual([]);
  return artifacts;
}
