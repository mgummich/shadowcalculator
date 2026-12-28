import { expect, test } from "@playwright/test";
import { runScenario } from "./harness";

const NOON_T = "2026-06-21T11:20:00Z";

test("phase 3/4: oriented facade self-shading and clear-sky POA irradiance readout", async ({ page }) => {
  const d = await runScenario(
    page,
    "phase4-surface-self-shaded",
    { t: NOON_T, scene: "solar", zoom: 17 },
    async (p) => {
      const panel = p.getByTestId("analysis-panel");
      await expect(panel).toContainText("Sunny now");
      await expect(panel).toContainText("W/m²");
      await expect(panel).toContainText("kWh/m²");

      // Switch receiving surface from horizontal ground to a vertical north-facing wall:
      // at northern summer noon the sun is due south, so a north facade self-shades.
      await p.getByTestId("surface-preset").selectOption("north-facade");
      await expect(panel).toContainText("Shaded now");
      await expect(panel).toContainText("surface self-shaded");
      await expect(panel).toContainText("0.0 W/m²");
    },
  );
  const analysis = d.analysis as {
    visibility: { sunny: boolean; directIrradianceWm2: number; occlusion: { kind: string } };
  } | null;
  expect(analysis?.visibility.sunny).toBe(false);
  expect(analysis?.visibility.occlusion.kind).toBe("surface-self-shaded");
  expect(analysis?.visibility.directIrradianceWm2).toBe(0);
});

test("phase 3/4: annual solar & irradiation summary shows seasonal solstice progression", async ({ page }) => {
  const d = await runScenario(
    page,
    "phase4-annual-summary",
    { t: NOON_T, scene: "exposure", zoom: 17 },
    async (p) => {
      await p.getByTestId("toggle-annual").click();
      const annual = p.getByTestId("annual-panel");
      await expect(annual).toBeVisible();
      await expect(annual).toContainText("kWh/m²");
    },
  );
  const annual = (d as unknown as {
    annualAnalysis?: {
      annual: {
        annualDirectSunHours: number;
        annualDirectIrradiationKwhPerM2: number;
        cardinalDays: {
          summerSolstice: { directSunHours: number };
          winterSolstice: { directSunHours: number };
        };
      };
    } | null;
  }).annualAnalysis;
  expect(annual).not.toBeNull();
  expect(annual!.annual.annualDirectSunHours).toBeGreaterThan(100);
  expect(annual!.annual.annualDirectIrradiationKwhPerM2).toBeGreaterThan(100);
  expect(annual!.annual.cardinalDays.summerSolstice.directSunHours).toBeGreaterThan(
    annual!.annual.cardinalDays.winterSolstice.directSunHours,
  );
});

test("phase 4: importing Overture GeoJSON loads buildings and surfaces both Overture and OSM attribution", async ({
  page,
}) => {
  const overtureDoc = JSON.stringify({
    type: "FeatureCollection",
    features: [
      {
        type: "Feature",
        id: "gers-munich-1",
        geometry: {
          type: "Polygon",
          coordinates: [
            [
              [11.5755, 48.1371],
              [11.5757, 48.1371],
              [11.5757, 48.1373],
              [11.5755, 48.1373],
              [11.5755, 48.1371],
            ],
          ],
        },
        properties: {
          height: 19.5,
          sources: [{ dataset: "OpenStreetMap", record_id: "w42" }],
        },
      },
    ],
  });

  const d = await runScenario(
    page,
    "phase4-import-overture",
    { t: NOON_T, lat: 48.1372, lon: 11.5756, zoom: 17 },
    async (p) => {
      await p.getByTestId("import-provider-file").setInputFiles({
        name: "munich-overture.geojson",
        mimeType: "application/geo+json",
        buffer: Buffer.from(overtureDoc, "utf8"),
      });
      await expect(p.getByTestId("building-row-overture:gers-munich-1")).toBeVisible();
      await expect(p.getByTestId("attribution")).toContainText("Overture Maps Foundation");
      await expect(p.getByTestId("attribution")).toContainText("OpenStreetMap");
    },
  );
  expect(d.obstacleCount).toBe(1);
});

test("phase 4: importing unsupported-CRS CityJSON surfaces unsupported-capability alert cleanly", async ({
  page,
}) => {
  // EPSG:27700 (OSGB36 / British National Grid) is outside OpenSun's WGS84 & UTM/ETRS89 CRS support.
  const unsupportedCityJson = JSON.stringify({
    type: "CityJSON",
    version: "1.1",
    metadata: { referenceSystem: "https://www.opengis.net/def/crs/EPSG/0/27700" },
    vertices: [[530000, 180000, 0]],
    CityObjects: {},
  });

  await runScenario(
    page,
    "phase4-import-cityjson-crs-error",
    { t: NOON_T, lat: 48.1372, lon: 11.5756, zoom: 17 },
    async (p) => {
      await p.getByTestId("import-provider-file").setInputFiles({
        name: "osgb36.city.json",
        mimeType: "application/json",
        buffer: Buffer.from(unsupportedCityJson, "utf8"),
      });
      const errAlert = p.getByTestId("import-error");
      await expect(errAlert).toBeVisible();
      await expect(errAlert).toContainText("EPSG:27700");
    },
  );
});

test("phase 4: reduced-motion time playback and shareable permalink", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await runScenario(
    page,
    "phase4-playback-share",
    { t: "2026-06-21T10:00:00Z", scene: "buildings", zoom: 17 },
    async (p) => {
      const shareHref = await p.getByTestId("share-url").getAttribute("href");
      expect(shareHref?.startsWith("?t=")).toBe(true);
      expect(shareHref).toContain("t=2026-06-21T10%3A00%3A00");
      expect(shareHref).toContain("lat=48.1372");

      const beforeSun = await p.getByTestId("sun").textContent();
      await p.getByTestId("time-play-toggle").click();
      await expect(p.getByTestId("sun")).not.toHaveText(beforeSun ?? "");
    },
  );
});
