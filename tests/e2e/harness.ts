import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
import { expect, type Page } from "@playwright/test";

const ARTIFACTS = path.resolve(import.meta.dirname, "..", "..", "artifacts");

/** URL param contract — see docs/reference/url-parameters.md. */
export type Scene = {
  /** Frozen instant, ISO-8601 UTC. */
  t: string;
  lat?: number;
  lon?: number;
  zoom?: number;
  /** Named bundled synthetic scene id (`solar`, `buildings`, `terrain`, `shadows`, `exposure`, `quality`). */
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
 * Origin of every `?scene=` verify scene (`crates/opensun-web/src/verify_scenes.rs`, Munich).
 * Kept in the black-box E2E harness because `tests/e2e/` never imports internal crate files, and
 * this coordinate is part of the public `?scene=` contract in `docs/reference/url-parameters.md`.
 */
export const VERIFY_SCENE_ORIGIN = { lon: 11.5756, lat: 48.1372 };

export const OVERPASS_URL = "https://overpass-api.de/api/interpreter";
export const DEM_URL_GLOB = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/**/*.png";

/**
 * Narrow console-error allow-list matching Chromium's built-in `"Failed to load resource: ..."`
 * network log emitted when a test deliberately aborts or returns HTTP 5xx on a mocked `page.route`.
 */
export const BROWSER_NETWORK_LOG =
  /^Failed to load resource: (net::ERR_FAILED|the server responded with a status of \d+)/;

/** Click `"Load data here"` and wait until the request settles (button re-enabled). */
export async function loadDataHere(page: Page): Promise<void> {
  await page.getByTestId("load-data").click();
  await expect(page.getByTestId("load-data")).toBeEnabled({ timeout: 15_000 });
}

/**
 * Reads back the exact GeoJSON fed to MapLibre's shadow source via `window.__opensun`
 * (`crates/opensun-web/src/diagnostics.rs`), avoiding viewport-clipped or tile-simplified
 * `queryRenderedFeatures()` geometry.
 */
export async function getShadowGeoJson(
  page: Page,
): Promise<GeoJSON.FeatureCollection<GeoJSON.Polygon>> {
  const geojson = await page.evaluate(() => window.__opensun.collect(0).then((d) => d.shadowGeoJson));
  if (geojson === null) throw new Error("window.__opensun.collect().shadowGeoJson is null: no map or shadow source yet");
  return geojson as GeoJSON.FeatureCollection<GeoJSON.Polygon>;
}

/**
 * Polls `window.__opensun.collect(0)` from Node until `map.loaded` is true.
 * Uses `page.evaluate()` rather than `page.waitForFunction(() => promise)` because
 * `raf` polling treats an unawaited `Promise` return value as synchronously truthy.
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

  // MapLibre style/source updates reach the WebGL canvas asynchronously across render frames,
  // so `waitForPaint()` waits until a frame reflecting all queued updates has painted before
  // capturing `screenshot.png`.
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
