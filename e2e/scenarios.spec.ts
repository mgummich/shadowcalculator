import { expect, test } from "@playwright/test";
import { runScenario } from "./harness";

const MUNICH = { lat: 48.1372, lon: 11.5756, zoom: 5 };

/**
 * Reference sun angles for Munich, produced by @opensun/solar (NREL SPA) and
 * cross-checked against an independent NOAA implementation: the two agree to
 * better than 0.005°. The 0.05° tolerance here proves the app is wired to the
 * real package, not the package's accuracy — that is packages/solar's own suite.
 */
const SUN = {
  "2026-06-21T10:00:00Z": { azimuthDeg: 142.0895, altitudeDeg: 61.1139 },
  "2026-12-21T15:30:00Z": { azimuthDeg: 235.9813, altitudeDeg: -1.8947 },
};

test("boot", async ({ page }) => {
  const d = await runScenario(page, "boot", { t: "2026-06-21T10:00:00Z", ...MUNICH });
  expect(d.map.loaded).toBe(true);
  expect(d.map.attribution, "basemap attribution must be visible").toContain("MapLibre");
  // map.loaded is not evidence of pixels: a style with every layer removed still loads.
  expect(d.map.renderedFeatureCount ?? 0, "features actually on screen").toBeGreaterThan(0);
  // Real MapLibre renders during a real camera move, not browser vsync cadence.
  expect(d.frames?.renders ?? 0, "MapLibre render events").toBeGreaterThan(10);
  expect(d.state?.timestampUtc).toBe("2026-06-21T10:00:00.000Z");
  expect(d.paramErrors).toEqual([]);
  expect(d.sun?.azimuthDeg).toBeCloseTo(SUN["2026-06-21T10:00:00Z"].azimuthDeg, 1);
  expect(d.sun?.altitudeDeg).toBeCloseTo(SUN["2026-06-21T10:00:00Z"].altitudeDeg, 1);
  expect(d.sun?.azimuthRad).toBeCloseTo((d.sun?.azimuthDeg ?? 0) * (Math.PI / 180), 12);
});

test("datetime-change", async ({ page }) => {
  const d = await runScenario(page, "datetime-change", { t: "2026-06-21T10:00:00Z", ...MUNICH }, async (p) => {
    await p.getByTestId("datetime").fill("2026-12-21T15:30");
    await expect(p.getByTestId("sun")).toContainText("altitude -1.89");
  });
  expect(d.state?.timestampUtc).toBe("2026-12-21T15:30:00.000Z");
  expect(d.sun?.azimuthDeg).toBeCloseTo(SUN["2026-12-21T15:30:00Z"].azimuthDeg, 1);
  expect(d.sun?.altitudeDeg).toBeCloseTo(SUN["2026-12-21T15:30:00Z"].altitudeDeg, 1);
});

test("bad-params", async ({ page }) => {
  // Out-of-range input at the URL trust boundary must be visible, not silently clamped.
  const d = await runScenario(page, "bad-params", { t: "2026-06-21T10:00:00Z", lat: 999, zoom: 5 }, async (p) => {
    await expect(p.getByTestId("param-errors")).toContainText("lat=999");
  });
  expect(d.paramErrors).toHaveLength(1);
  expect(d.state?.center.lat, "rejected value must not be clamped to 90").toBe(48.1372);
});
