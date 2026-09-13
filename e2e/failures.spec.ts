import { expect, test, type Page } from "@playwright/test";
import { runScenario, sceneUrl, waitForMapLoaded } from "./harness";

/**
 * Failure scenarios for `loadScene`'s two independent network fetches (buildings via
 * Overpass, terrain via AWS DEM tiles — see apps/web/src/app.tsx `handleLoadDataHere`).
 * Every scenario intercepts the network with `page.route`, so none of this suite needs
 * the real Overpass/AWS endpoints.
 */

const OVERPASS_URL = "https://overpass-api.de/api/interpreter";
const DEM_URL_GLOB = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/**/*.png";

const EMPTY_OVERPASS_BODY = JSON.stringify({ elements: [] });
/** A single closed-way building, same fixture shape as packages/provider-osm/src/parse.test.ts. */
const ONE_BUILDING_OVERPASS_BODY = JSON.stringify({
  elements: [
    { type: "node", id: 1, lon: 11.5756, lat: 48.1372 },
    { type: "node", id: 2, lon: 11.5758, lat: 48.1372 },
    { type: "node", id: 3, lon: 11.5758, lat: 48.1374 },
    { type: "node", id: 4, lon: 11.5756, lat: 48.1374 },
    { type: "way", id: 10, nodes: [1, 2, 3, 4, 1], tags: { building: "yes" } },
  ],
});

// Chromium's DevTools logs a console *error* for every resource a fetch() gets back a
// non-2xx status for or that a `page.route` aborts — "Failed to load resource: net::
// ERR_FAILED" for an abort, "Failed to load resource: the server responded with a status
// of 500 ..." for an HTTP error. Both are the BROWSER's own network log, not an
// application error: `fetchOverpass`/`loadElevationGrid` already turn these into
// `SourceInfo.status: "failed"` without throwing. Only the scenarios below that
// deliberately fail a `page.route` pass this pattern to `runScenario`, and it is scoped
// to Chromium's fixed "Failed to load resource: ..." prefix so a real thrown JS error or
// React warning can never match it.
const BROWSER_NETWORK_LOG = /^Failed to load resource: (net::ERR_FAILED|the server responded with a status of \d+)/;

async function loadDataHere(page: Page): Promise<void> {
  await page.getByTestId("load-data").click();
  // The button is disabled ("Loading...") for the duration of the fetch; wait for it to
  // re-enable so the assertions below read the settled result, not a transient one.
  await expect(page.getByTestId("load-data")).toBeEnabled({ timeout: 15_000 });
}

async function assertStillInteractive(page: Page): Promise<void> {
  // The app must not be wedged after a provider failure: the time input still works.
  const before = await page.getByTestId("sun").textContent();
  await page.getByTestId("datetime").fill("2026-06-21T11:00");
  await expect(page.getByTestId("sun")).not.toHaveText(before ?? "");
}

test("failure: Overpass unreachable (network abort)", async ({ page }) => {
  await page.route(OVERPASS_URL, (route) => route.abort("failed"));
  // DEM is independent of the Overpass failure under test, but the app requests it too
  // on every "Load data here" click; aborting it as well keeps this scenario's network
  // fully mocked (no real AWS request) without this being the DEM-failure assertion.
  await page.route(DEM_URL_GLOB, (route) => route.abort("failed"));
  const d = await runScenario(
    page,
    "failure-overpass-abort",
    { t: "2026-06-21T10:00:00Z" },
    async (p) => {
      await loadDataHere(p);
      const panel = await p.locator("body").innerText();
      expect(panel).toMatch(/OpenStreetMap via Overpass.*failed/s);
    },
    [BROWSER_NETWORK_LOG],
  );
  expect(d.providerFailures?.some((f) => /osm|overpass/i.test(f)), JSON.stringify(d.providerFailures)).toBe(true);
  await assertStillInteractive(page);
});

test("failure: Overpass returns HTTP 500", async ({ page }) => {
  await page.route(OVERPASS_URL, (route) => route.fulfill({ status: 500, body: "nope" }));
  // No abort here, but Chromium's DevTools still logs a "Failed to load resource" console
  // error for the 500 response itself — see BROWSER_NETWORK_LOG above.
  await page.route(DEM_URL_GLOB, (route) => route.abort("failed"));
  const d = await runScenario(
    page,
    "failure-overpass-500",
    { t: "2026-06-21T10:00:00Z" },
    async (p) => {
      await loadDataHere(p);
      const panel = await p.locator("body").innerText();
      expect(panel).toMatch(/OpenStreetMap via Overpass.*failed/s);
    },
    [BROWSER_NETWORK_LOG],
  );
  expect(d.providerFailures?.some((f) => f.includes("500")), JSON.stringify(d.providerFailures)).toBe(true);
  await assertStillInteractive(page);
});

test("failure: DEM unavailable — buildings still load, terrain reports failure", async ({ page }) => {
  await page.route(OVERPASS_URL, (route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: ONE_BUILDING_OVERPASS_BODY }),
  );
  await page.route(DEM_URL_GLOB, (route) => route.abort("failed"));
  const d = await runScenario(
    page,
    "failure-dem-abort",
    { t: "2026-06-21T10:00:00Z" },
    async (p) => {
      await loadDataHere(p);
      const panel = await p.locator("body").innerText();
      expect(panel).toMatch(/AWS Terrain Tiles \(Mapzen\/Terrarium\).*failed/s);
    },
    [BROWSER_NETWORK_LOG],
  );
  expect(d.obstacleCount, "buildings must still load when only DEM fails").toBe(1);
  expect(d.terrainStatus, "terrain must report the failure, not silently disappear").toContain("failed");
  await assertStillInteractive(page);
});

test("failure: both Overpass and DEM unavailable", async ({ page }) => {
  await page.route(OVERPASS_URL, (route) => route.abort("failed"));
  await page.route(DEM_URL_GLOB, (route) => route.abort("failed"));
  const d = await runScenario(
    page,
    "failure-both-abort",
    { t: "2026-06-21T10:00:00Z" },
    async (p) => {
      await loadDataHere(p);
      const panel = await p.locator("body").innerText();
      expect(panel).toMatch(/OpenStreetMap via Overpass.*failed/s);
      expect(panel).toMatch(/AWS Terrain Tiles \(Mapzen\/Terrarium\).*failed/s);
    },
    [BROWSER_NETWORK_LOG],
  );
  expect(d.obstacleCount).toBe(0);
  expect(d.terrainStatus).toContain("failed");
  await assertStillInteractive(page);
});

test("failure: navigating away discards a pending provider load", async ({ page }) => {
  await page.route(OVERPASS_URL, async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 2000));
    // The page may already be gone by the time this fires; a rejected fulfill here is a
    // Node-side promise, never a browser console error, so it is safe to swallow.
    await route
      .fulfill({ status: 200, contentType: "application/json", body: EMPTY_OVERPASS_BODY })
      .catch(() => undefined);
  });
  await page.route(DEM_URL_GLOB, (route) => route.abort("failed"));

  await page.goto(sceneUrl({ t: "2026-06-21T10:00:00Z" }));
  await waitForMapLoaded(page);
  // Click directly (not the `loadDataHere` helper, which awaits completion) and
  // confirm the button is disabled — i.e. the request is genuinely still in
  // flight — before navigating. Defect D3: the helper's own wait absorbs the
  // whole 2s route delay, so by the time it returned nothing was in flight any
  // more and the "race" below raced nothing.
  await page.getByTestId("load-data").click();
  await expect(page.getByTestId("load-data"), "provider load must still be in flight").toBeDisabled();

  // Navigate to a different location before that load resolves. runScenario re-navigates
  // (a full page navigation), which is the strongest possible guarantee that the stale
  // in-flight request cannot land: its JS realm is gone.
  const d = await runScenario(
    page,
    "failure-navigation-race",
    { t: "2026-06-21T10:00:00Z", lat: 52.52, lon: 13.405, zoom: 6 },
    undefined,
    [BROWSER_NETWORK_LOG],
  );
  expect(d.state?.center, "fresh navigation must show the NEW location, not a stale one").toEqual({
    lat: 52.52,
    lon: 13.405,
  });
  expect(d.obstacleCount, "no load was requested on the fresh page: must not inherit the discarded result").toBeNull();
});
