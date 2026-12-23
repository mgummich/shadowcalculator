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
 * Origin of every `?scene=` verify scene, duplicated from
 * apps/web/src/verify-scenes.ts's `ORIGIN` (Munich). e2e must not import app source
 * (apps/web is owned elsewhere), and this coordinate is a stable part of the `?scene=`
 * contract documented in docs/DEVELOPMENT.md, not an implementation detail.
 */
export const VERIFY_SCENE_ORIGIN = { lon: 11.5756, lat: 48.1372 };

/**
 * Reads back the exact GeoJSON the app fed to MapLibre's shadow source — not
 * `queryRenderedFeatures()`, whose geometry is tile-simplified and viewport-clipped and
 * therefore unfit for a metre-precision check. MapLibre's own `GeoJSONSource.getData()`
 * returns the raw, unprocessed data passed to `setData()`.
 *
 * Read through `window.__opensun`'s `shadowGeoJson` field (apps/web/src/diagnostics.ts),
 * the app's own diagnostics seam — not by reaching into MapLibre/React internals (a
 * React fiber walk, previously used here, breaks on any unrelated hook-order change).
 */
export async function getShadowGeoJson(
  page: Page,
): Promise<GeoJSON.FeatureCollection<GeoJSON.Polygon>> {
  const geojson = await page.evaluate(() => window.__opensun.collect(0).then((d) => d.shadowGeoJson));
  if (geojson === null) throw new Error("window.__opensun.collect().shadowGeoJson is null: no map or shadow source yet");
  return geojson as GeoJSON.FeatureCollection<GeoJSON.Polygon>;
}

/**
 * Waits until `window.__opensun.collect(0)` reports `map.loaded`.
 *
 * NOT `page.waitForFunction(() => promise)` (Defect C3 regression): this
 * Playwright install's default `raf` polling checks the SYNCHRONOUS return
 * value of the predicate for truthiness — a `Promise` object is always
 * truthy — so it is satisfied on the very first animation frame, before the
 * promise it returns ever resolves. The wait becomes a near no-op: every
 * caller raced the map's real "load" event and only usually won because a
 * subsequent `waitForLoadState("networkidle")` happened to add enough slack.
 * Proof: `window.__opensun.collect(0).then((d) => d.map.loaded)` observed
 * resolving in ~1/6 real runs before the map had actually loaded, with
 * `getShadowGeoJson` then failing because no source existed yet.
 *
 * This polls from Node instead, via repeated `page.evaluate()` calls —
 * `evaluate()` itself correctly awaits an async page function on every call,
 * so each poll observes the real, current value.
 */
export async function waitForMapLoaded(page: Page, timeoutMs = 30_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const loaded = await page.evaluate(() => window.__opensun.collect(0).then((d) => d.map.loaded));
    if (loaded) return;
    if (Date.now() >= deadline) {
      throw new Error(`waitForMapLoaded: map.loaded still false after ${timeoutMs} ms`);
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

/**
 * Loads a scenario, waits for a painted map, samples fps for real, writes
 * artifacts/<name>/{screenshot.png,diagnostics.json} and fails on any console
 * error or uncaught rejection.
 *
 * `allowConsole` is a narrow, explicit, per-call allow-list for console *error*
 * messages that are the BROWSER's own network log, not an application error — e.g.
 * Chromium logs "Failed to load resource: net::ERR_FAILED" for every request a
 * `page.route(...).abort()` kills, and that is not evidence of an app bug. Only a
 * failure scenario that itself aborts a route should ever pass one, and each pattern
 * must be specific enough that a real application error could never match it. The
 * default stays empty: every other scenario, including the rest of the failure
 * scenarios (HTTP-level failures, no aborts), keeps the zero-console-error gate as-is.
 */
export async function runScenario(
  page: Page,
  name: string,
  scene: Scene,
  act?: (page: Page) => Promise<void>,
  allowConsole: readonly RegExp[] = [],
): Promise<Artifacts> {
  const consoleErrors: string[] = [];
  const pageErrors: string[] = [];
  page.on("console", (msg) => {
    if (msg.type() === "error") consoleErrors.push(msg.text());
  });
  page.on("pageerror", (err) => pageErrors.push(`${err.name}: ${err.message}`));

  const url = sceneUrl(scene);
  await page.goto(url);
  await waitForMapLoaded(page);
  await page.waitForLoadState("networkidle");
  if (act) await act(page);

  // A MapLibre style change reaches the canvas several render frames after the React update
  // that caused it (measured: 4 renders for the quality-overlay toggle), so a screenshot
  // taken right after `act` captures the state BEFORE the action — an artifact that
  // silently contradicts the feature it is supposed to evidence. `waitForPaint` goes
  // through the app's own diagnostics seam and resolves true only once the map has painted
  // a frame reflecting everything queued so far; false means it timed out and the artifact
  // below may show a stale or partial frame, which must fail loudly, not pass quietly.
  const painted = await page.evaluate(() => window.__opensun.waitForPaint());
  expect(painted, `${name}: the map never painted after the scenario action (screenshot would be stale)`).toBe(true);

  const dir = path.join(ARTIFACTS, name);
  await mkdir(dir, { recursive: true });
  await page.screenshot({ path: path.join(dir, "screenshot.png") });

  const collected = await page.evaluate(() => window.__opensun.collect(1000));
  const artifacts: Artifacts = { scenario: name, url, ...collected, consoleErrors, pageErrors };
  await writeFile(path.join(dir, "diagnostics.json"), `${JSON.stringify(artifacts, null, 2)}\n`);

  const unexpectedConsoleErrors = consoleErrors.filter((e) => !allowConsole.some((re) => re.test(e)));
  expect(unexpectedConsoleErrors, "console errors (narrow allow-list applied)").toEqual([]);
  expect(pageErrors, "uncaught page errors").toEqual([]);
  expect(collected.errors, "window error events").toEqual([]);
  expect(collected.unhandledRejections, "unhandled rejections").toEqual([]);

  // Every scenario, not just boot: map.loaded is not evidence of pixels — a style with
  // its layers stripped still loads and would otherwise ship an all-white screenshot.
  expect(collected.map.renderedFeatureCount ?? 0, `${name}: features actually on screen`)
    .toBeGreaterThan(0);

  // The artifact must not assert a camera position the map is not at.
  const { state, map } = collected;
  expect(map.camera, `${name}: map camera`).not.toBeNull();
  expect(state, `${name}: app state`).not.toBeNull();
  if (map.camera !== null && state !== null) {
    expect(map.camera.lat, `${name}: camera latitude vs state`).toBeCloseTo(state.center.lat, 6);
    expect(map.camera.lon, `${name}: camera longitude vs state`).toBeCloseTo(state.center.lon, 6);
    expect(map.camera.zoom, `${name}: camera zoom vs state`).toBeCloseTo(state.zoom, 9);
  }
  return artifacts;
}
