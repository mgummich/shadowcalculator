import { expect, test } from "@playwright/test";
import { runScenario } from "./harness";

const MUNICH = { lat: 48.1372, lon: 11.5756, zoom: 5 };

/**
 * Reference sun angles for Munich (NREL SPA cross-checked against NOAA to < 0.005°).
 * The 0.05° tolerance here verifies the browser UI is wired to `opensun-solar`
 * (whose own sub-0.0005° SPA accuracy is pinned in `crates/validation/src/pvlib.rs`).
 */
const SUN = {
  "2026-06-21T10:00:00Z": { azimuthDeg: 142.0895, altitudeDeg: 61.1139 },
  "2026-12-21T15:30:00Z": { azimuthDeg: 235.9813, altitudeDeg: -1.8947 },
};

test("boot", async ({ page }) => {
  const d = await runScenario(page, "boot", { t: "2026-06-21T10:00:00Z", ...MUNICH });
  expect(d.map.loaded).toBe(true);
  expect(d.map.attribution, "basemap attribution must be visible").toContain("MapLibre");
  // `sampleFrames` drives an `easeTo` camera move while recording `renderFps` and
  // `idleRafCadenceFps` into `diagnostics.json`; assert render-loop liveness (`renders > 0`)
  // without flaking on network-bound basemap tile fetches.
  expect(d.frames!.renders, "map must actually render during the camera move").toBeGreaterThan(0);
  expect(d.state?.timestampUtc).toBe("2026-06-21T10:00:00.000Z");
  expect(d.paramErrors).toEqual([]);
  expect(d.sun?.azimuthDeg).toBeCloseTo(SUN["2026-06-21T10:00:00Z"].azimuthDeg, 1);
  expect(d.sun?.altitudeDeg).toBeCloseTo(SUN["2026-06-21T10:00:00Z"].altitudeDeg, 1);
  // Against the pinned reference converted independently — comparing the two published
  // fields to each other cannot fail, since both come from the same radian value.
  expect(d.sun?.azimuthRad).toBeCloseTo(SUN["2026-06-21T10:00:00Z"].azimuthDeg * (Math.PI / 180), 3);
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

/**
 * The URL trust boundary, checked directly: no artifacts, because a rejected `t`
 * falls back to the current time and a screenshot of it would not be reproducible.
 */
test("rejects malformed URL parameters", async ({ page }) => {
  const consoleErrors: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error") consoleErrors.push(m.text());
  });

  const cases: [query: string, expected: string][] = [
    ["lat=&lon=", "lat= is not a decimal"],
    ["lat=0x30", "lat=0x30 is not a decimal"],
    ["lat=%2048.1", "is not a decimal"],
    ["lat=1e999", "lat=1e999 is not a decimal"],
    ["lat=NaN", "lat=NaN is not a decimal"],
    ["lat=999", "not a decimal number in [-90, 90]"],
    ["lat=48&lat=999", "lat given 2 times"],
    ["lat=999&lat=48", "lat given 2 times"],
    ["t=2026-06-21T10:00:00", "has no UTC offset"],
    ["t=not-a-date", "is not an ISO-8601 instant"],
  ];

  for (const [query, expected] of cases) {
    await page.goto(`/?${query}`);
    const d = await page.evaluate(() => window.__opensun.collect(0));
    expect(d.paramErrors.join("\n"), query).toContain(expected);
    // Rejected input must never survive as a plausible coordinate (Null Island included).
    expect(d.state?.center, query).toEqual({ lat: 48.1372, lon: 11.5756 });
  }

  // Accepted forms, for contrast: an explicit offset is a fixed instant, machine tz or not.
  for (const t of ["2026-06-21T10:00:00Z", "2026-06-21T12:00:00+02:00"]) {
    await page.goto(`/?t=${encodeURIComponent(t)}`);
    const d = await page.evaluate(() => window.__opensun.collect(0));
    expect(d.paramErrors, t).toEqual([]);
    expect(d.state?.timestampUtc, t).toBe("2026-06-21T10:00:00.000Z");
  }

  expect(consoleErrors).toEqual([]);
});
