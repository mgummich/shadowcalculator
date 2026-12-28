import { expect, test } from "@playwright/test";
import { enuToLonLat } from "./wgs84";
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

// `?scene=exposure` places an 8m-halfwidth, 20m-tall blocker building 15m west of the origin
// (`crates/opensun-web/src/verify_scenes.rs`), shading the origin at 16:00Z (sun altitude 29.6°,
// azimuth 273.0°, shadow reach ~28m east of origin) while leaving 50m east clear.
const EXPOSURE_T = "2026-06-21T16:00:00Z";
const CLEAR_POINT_OFFSET_M = { e: 50, n: 0 };

test("keyboard-only point placement (Tab + Enter, no click) updates the analysis", async ({ page }) => {
  const clearPoint = enuToLonLat(VERIFY_SCENE_ORIGIN, CLEAR_POINT_OFFSET_M);
  const d = await runScenario(page, "keyboard-point-placement", { t: EXPOSURE_T, scene: "exposure" }, async (p) => {
    await expect(p.getByTestId("analysis-panel")).toContainText("Shaded now");

    await p.getByTestId("obs-lat").fill(String(clearPoint.lat));
    await p.getByTestId("obs-lon").fill(String(clearPoint.lon));
    // Keyboard-only activation: Tab from `obs-lon` onto `set-point` (`crates/opensun-web/src/app.rs`
    // DOM tab order: `obs-lat -> obs-lon -> set-point`), then Enter.
    await p.getByTestId("obs-lon").press("Tab");
    await expect(p.getByTestId("set-point")).toBeFocused();
    await p.keyboard.press("Enter");

    await expect(p.getByTestId("analysis-panel")).toContainText("Sunny now");
  });
  expect((d.analysis as { visibility: { occlusion: { kind: string } } }).visibility.occlusion.kind).toBe("clear");
});
