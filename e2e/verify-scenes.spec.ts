import { expect, test } from "@playwright/test";
import { lonLatToEnu } from "@opensun/geometry";
import { getShadowGeoJson, runScenario, VERIFY_SCENE_ORIGIN } from "./harness";

/**
 * One scenario per bundled `?scene=` verify scene (apps/web/src/verify-scenes.ts).
 * Every scene is in-memory and network-free; the app's own gate in `runScenario`
 * still applies (zero console/page errors, renderedFeatureCount > 0, camera == state).
 */

// Same Munich reference sun position as e2e/scenarios.spec.ts's `SUN`, restated here
// because it is an independently pinned literal (NREL SPA cross-checked against NOAA
// to better than 0.005 deg) rather than something read back from the app.
const SOLAR_T = "2026-06-21T10:00:00Z";
const SOLAR_REFERENCE = { azimuthDeg: 142.0895, altitudeDeg: 61.1139 };

test("verify-solar: sun readout matches the independently-pinned reference angle", async ({ page }) => {
  const d = await runScenario(page, "verify-solar", { t: SOLAR_T, scene: "solar" });
  expect(d.sun?.azimuthDeg).toBeCloseTo(SOLAR_REFERENCE.azimuthDeg, 1);
  expect(d.sun?.altitudeDeg).toBeCloseTo(SOLAR_REFERENCE.altitudeDeg, 1);
  await expect(page.getByTestId("sun")).toContainText("altitude 61.1");
  // No obstacles in this scene: the readout is sun position alone.
  expect(d.obstacleCount).toBe(0);
});

test("verify-buildings: obstacleCount and the height-quality legend match the scene", async ({ page }) => {
  const d = await runScenario(page, "verify-buildings", { t: SOLAR_T, scene: "buildings", zoom: 18 });
  // apps/web/src/verify-scenes.ts's `buildingsScene`: one building per heightQuality tier.
  expect(d.obstacleCount).toBe(5);
  const panelText = await page.locator("body").innerText();
  expect(panelText).toContain("Buildings: 5");
  for (const [label, count] of [
    ["Surveyed", 1],
    ["Explicit height", 1],
    ["Estimated from storeys", 1],
    ["Inferred (guessed)", 1],
    ["Default (unknown)", 1],
  ] as const) {
    // Height-quality tier + provenance count, both visible in the legend row.
    expect(panelText, `legend row for "${label}"`).toContain(`${label}: ${count}`);
  }
});

test("verify-terrain: sun blocked by terrain, terrainStatus non-null", async ({ page }) => {
  // Pinned instant where the real (NREL SPA) sun for Munich sits low in the west,
  // comfortably inside the synthetic ridge's shadow. The ridge starts 800m west of the
  // origin at 500m tall (apps/web/src/verify-scenes.ts), and the DEM's own grid
  // discretisation (a 64x64 raster at zoom 11) shifts the exact transition a few minutes
  // from the naive atan(500m / 800m) ~= 32.0deg estimate — the app itself reports the
  // transition as "Next shade: 16:06Z" at 16:00Z, so 16:20Z gives 14 minutes of margin.
  const d = await runScenario(page, "verify-terrain", { t: "2026-06-21T16:20:00Z", scene: "terrain", zoom: 18 });
  expect(d.terrainStatus).not.toBeNull();
  expect(d.terrainStatus).toContain("loaded");
  await expect(page.getByTestId("analysis-panel")).toContainText(/terrain/i);
  const panelText = await page.locator("body").innerText();
  const m = /terrain \(horizon altitude ([\d.]+)/i.exec(panelText);
  expect(m, "occlusion text must report a terrain horizon altitude").not.toBeNull();
  const horizonDeg = Number(m?.[1]);
  // Sanity bound from the ridge geometry (500m tall, 800-3000m away): a real terrain
  // horizon computation here must land well inside 10-40deg; 0deg or 90deg would mean
  // the horizon march is not actually using the ridge.
  expect(horizonDeg).toBeGreaterThan(10);
  expect(horizonDeg).toBeLessThan(40);
});

// A single 10m cube; the `shadows` scene now runs the REAL (timestamp-derived) sun, same
// as every other scene (apps/web/src/verify-scenes.ts no longer has a `fixedSun` escape
// hatch — see M1-FIX-B2). `SHADOWS_T` is a pinned instant where the real sun for
// VERIFY_SCENE_ORIGIN (NREL SPA, same engine as SOLAR_REFERENCE above) happens to sit
// close to 45deg altitude due south. `SUN_REFERENCE` is that angle, independently pinned
// exactly like `SOLAR_REFERENCE`; the expected shadow geometry below is derived from it
// by plain trigonometry, not copied from the app's own output.
const SHADOWS_T = "2026-03-28T11:19:00Z";
const SUN_REFERENCE = { azimuthDeg: 180.0906, altitudeDeg: 44.9518 };
const DEG_TO_RAD = Math.PI / 180;

const CUBE_HALF_SIZE_M = 5;
const CUBE_HEIGHT_M = 10;
// Shadow length = height / tan(altitude); shadow points opposite the sun's azimuth.
const EXPECTED_SHADOW_LENGTH_M = CUBE_HEIGHT_M / Math.tan(SUN_REFERENCE.altitudeDeg * DEG_TO_RAD);
const SHADOW_AZIMUTH_RAD = (SUN_REFERENCE.azimuthDeg * DEG_TO_RAD + Math.PI) % (2 * Math.PI);
const EXPECTED_SHADOW_E_M = EXPECTED_SHADOW_LENGTH_M * Math.sin(SHADOW_AZIMUTH_RAD);
const EXPECTED_SHADOW_N_M = EXPECTED_SHADOW_LENGTH_M * Math.cos(SHADOW_AZIMUTH_RAD);
// WGS84 ENU round-trip error at these distances is sub-millimetre (packages/geometry's
// own measured figures); this tolerance is dominated by the shadow geometry pipeline's
// own floating-point arithmetic and by SUN_REFERENCE's own 4-decimal rounding, not the
// coordinate conversion.
const SHADOW_TOLERANCE_M = 0.5;

test("verify-shadows: shadow geometry matches the cube height and the pinned sun angle", async ({ page }) => {
  const d = await runScenario(page, "verify-shadows", { t: SHADOWS_T, scene: "shadows", zoom: 18 });
  expect(d.obstacleCount).toBe(1);
  expect(d.sun?.azimuthDeg).toBeCloseTo(SUN_REFERENCE.azimuthDeg, 1);
  expect(d.sun?.altitudeDeg).toBeCloseTo(SUN_REFERENCE.altitudeDeg, 1);

  const geojson = await getShadowGeoJson(page);
  expect(geojson.features.length, "shadow layer must have drawn a shadow").toBeGreaterThan(0);

  let maxN = -Infinity;
  let minN = Infinity;
  let maxE = -Infinity;
  let minE = Infinity;
  for (const feature of geojson.features) {
    for (const ring of feature.geometry.coordinates) {
      for (const [lon, lat] of ring) {
        const { e, n } = lonLatToEnu(VERIFY_SCENE_ORIGIN, { lon: lon as number, lat: lat as number });
        maxN = Math.max(maxN, n);
        minN = Math.min(minN, n);
        maxE = Math.max(maxE, e);
        minE = Math.min(minE, e);
      }
    }
  }

  // North extent: cube's north edge (+5m) plus the shadow's north component.
  const expectedMaxN = CUBE_HALF_SIZE_M + EXPECTED_SHADOW_N_M;
  expect(Math.abs(maxN - expectedMaxN), `shadow north extent (expected ~${expectedMaxN.toFixed(2)}m)`).toBeLessThan(
    SHADOW_TOLERANCE_M,
  );
  // Near-due-south sun: only a tiny east/west offset, from EXPECTED_SHADOW_E_M.
  const expectedMaxE = CUBE_HALF_SIZE_M + Math.max(0, EXPECTED_SHADOW_E_M);
  const expectedMinE = -CUBE_HALF_SIZE_M + Math.min(0, EXPECTED_SHADOW_E_M);
  expect(maxE).toBeLessThan(expectedMaxE + SHADOW_TOLERANCE_M);
  expect(minE).toBeGreaterThan(expectedMinE - SHADOW_TOLERANCE_M);
  // Must not extend south of the cube's own south edge.
  expect(minN).toBeGreaterThan(-CUBE_HALF_SIZE_M - SHADOW_TOLERANCE_M);
});

test("verify-exposure: intervalMinutes shown, sunnyIntervals sum to directSunHours", async ({ page }) => {
  const d = await runScenario(page, "verify-exposure", { t: SOLAR_T, scene: "exposure", zoom: 18 });
  const analysis = d.analysis as {
    exposure: {
      intervalMinutes: number;
      directSunHours: number;
      sunnyIntervals: readonly { start: number; end: number }[];
    };
  } | null;
  expect(analysis).not.toBeNull();
  const exposure = analysis!.exposure;
  expect(exposure.intervalMinutes).toBeGreaterThan(0);

  const summedHours = exposure.sunnyIntervals.reduce((sum, iv) => sum + (iv.end - iv.start), 0) / 3_600_000;
  // Both figures come from the same sampled grid (packages/shadow-cpu/src/exposure.ts:
  // "Merged sunny runs ... lengths sum to directSunHours"); floating-point summation
  // tolerance only, not a physical tolerance.
  expect(summedHours).toBeCloseTo(exposure.directSunHours, 6);

  const panelText = await page.locator("body").innerText();
  expect(panelText).toContain(`Sampling interval: ${exposure.intervalMinutes} min`);
  expect(panelText).toContain(`Today's total direct sun: ${exposure.directSunHours.toFixed(2)} h`);
});
