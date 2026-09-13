import { expect, test } from "@playwright/test";
import { enuToLonLat } from "@opensun/geometry";
import { getShadowGeoJson, runScenario, VERIFY_SCENE_ORIGIN } from "./harness";

const SOLAR_T = "2026-06-21T10:00:00Z";

test("time slider: a single change moves both the sun angle and the shadow geometry", async ({ page }) => {
  let before: { azimuthDeg: number; altitudeDeg: number } | undefined;
  let shadowBefore: unknown;
  const d = await runScenario(page, "time-slider-single-change", { t: SOLAR_T, scene: "buildings" }, async (p) => {
    shadowBefore = await getShadowGeoJson(p);
    const sunText = await p.getByTestId("sun").textContent();
    const m = /azimuth ([\d.]+).*altitude (-?[\d.]+)/.exec(sunText ?? "");
    before = { azimuthDeg: Number(m?.[1]), altitudeDeg: Number(m?.[2]) };

    const slider = p.getByTestId("time-slider");
    await slider.focus();
    await slider.press("ArrowRight");
  });

  // A five-degree-of-freedom sun barely moves in a few minutes: require only that it
  // measurably changed, not a specific magnitude.
  const SUN_CHANGE_EPSILON_DEG = 0.0001;
  expect(Math.abs((d.sun?.azimuthDeg ?? 0) - (before?.azimuthDeg ?? 0))).toBeGreaterThan(SUN_CHANGE_EPSILON_DEG);

  const shadowAfter = await getShadowGeoJson(page);
  expect(shadowAfter).not.toEqual(shadowBefore);
});

test("time slider: 10 rapid changes leave the app consistent and error-free", async ({ page }) => {
  const RAPID_CHANGE_COUNT = 10;
  await runScenario(page, "time-slider-rapid-changes", { t: SOLAR_T, scene: "buildings" }, async (p) => {
    const slider = p.getByTestId("time-slider");
    await slider.focus();
    for (let i = 0; i < RAPID_CHANGE_COUNT; i++) {
      await slider.press("ArrowRight");
    }
    // runScenario's own gates (zero console/page errors, zero unhandled rejections,
    // camera == state, renderedFeatureCount > 0) are the pass/fail signal here.
  });
});

test("click-to-analyze: clicking the map produces a sunny/shaded result panel", async ({ page }) => {
  await runScenario(page, "click-to-analyze", { t: SOLAR_T, scene: "buildings" }, async (p) => {
    // Click well clear of the overlay panel (top-left, <= ~390px wide).
    await p.mouse.click(900, 200);
    await expect(p.getByTestId("analysis-panel")).toContainText(/Sunny now|Shaded now/);
  });
});

// Point placed via `?scene=exposure`'s own blocker building (apps/web/src/verify-scenes.ts:
// an 8m-halfwidth, 20m-tall building 15m west of the origin) shades the origin at this
// pinned instant (confirmed independently by calling `pointSunVisibility` directly:
// sun altitude 29.6deg/azimuth 273.0deg, occlusion "building"), and a point 50m east of
// the origin is clear of that shadow (shadow reaches only ~28m east of the origin: shadow
// length 20m / tan(29.6deg) ~= 35.3m east of the blocker's own east edge at -7m).
const EXPOSURE_T = "2026-06-21T16:00:00Z";
const CLEAR_POINT_OFFSET_M = { e: 50, n: 0 };

test("keyboard-only point placement (Tab + Enter, no click) updates the analysis", async ({ page }) => {
  const clearPoint = enuToLonLat(VERIFY_SCENE_ORIGIN, CLEAR_POINT_OFFSET_M);
  const d = await runScenario(page, "keyboard-point-placement", { t: EXPOSURE_T, scene: "exposure" }, async (p) => {
    await expect(p.getByTestId("analysis-panel")).toContainText("Shaded now");

    await p.getByTestId("obs-lat").fill(String(clearPoint.lat));
    await p.getByTestId("obs-lon").fill(String(clearPoint.lon));
    // Keyboard-only activation: Tab from the last filled field onto the button (DOM tab
    // order in apps/web/src/app.tsx: obs-lat -> obs-lon -> set-point), then Enter. No
    // `.click()` anywhere in this test.
    await p.getByTestId("obs-lon").press("Tab");
    await expect(p.getByTestId("set-point")).toBeFocused();
    await p.keyboard.press("Enter");

    await expect(p.getByTestId("analysis-panel")).toContainText("Sunny now");
  });
  expect((d.analysis as { visibility: { occlusion: { kind: string } } }).visibility.occlusion.kind).toBe("clear");
});
