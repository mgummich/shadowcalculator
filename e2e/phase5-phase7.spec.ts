import { expect, test } from "@playwright/test";
import { runScenario } from "./harness";

const NOON_T = "2026-06-21T11:20:00Z";

test("phase 5: importing EPSG:25832 ETRS89 UTM Munich LoD2 CityJSON reprojects and activates 3D pitched roof mesh", async ({
  page,
}) => {
  // Munich Marienplatz (~11.5756 E, 48.1372 N) in ETRS89 / UTM zone 32N (EPSG:25832):
  // Easting ~691_590 m, Northing ~5_334_740 m; eaves = 6 m (520 -> 526 m), ridge = 11 m (531 m).
  const munichLod2Utm = JSON.stringify({
    type: "CityJSON",
    version: "1.1",
    metadata: {
      datasetTitle: "Munich LoD2 ETRS89",
      referenceSystem: "https://www.opengis.net/def/crs/EPSG/0/25832",
    },
    vertices: [
      [691582, 5334732, 520],
      [691598, 5334732, 520],
      [691598, 5334748, 520],
      [691582, 5334748, 520],
      [691582, 5334732, 526],
      [691598, 5334732, 526],
      [691598, 5334748, 526],
      [691582, 5334748, 526],
      [691598, 5334740, 531],
      [691582, 5334740, 531],
    ],
    CityObjects: {
      "munich-gable-1": {
        type: "Building",
        attributes: { roofType: "gabled", measuredHeight: 11 },
        geometry: [
          {
            type: "Solid",
            lod: "2.2",
            boundaries: [
              [
                [[0, 1, 2, 3]],
                [[0, 1, 5, 4]],
                [[1, 2, 6, 5]],
                [[2, 3, 7, 6]],
                [[3, 0, 4, 7]],
                [[4, 5, 8, 9]],
                [[6, 7, 9, 8]],
              ],
            ],
            semantics: {
              surfaces: [
                { type: "GroundSurface" },
                { type: "WallSurface" },
                { type: "RoofSurface" },
              ],
              values: [[0, 1, 1, 1, 1, 2, 2]],
            },
          },
        ],
      },
    },
  });

  const d = await runScenario(
    page,
    "phase5-cityjson-utm-lod2-roof",
    { t: NOON_T, lat: 48.1372, lon: 11.5756, zoom: 17 },
    async (p) => {
      await p.getByTestId("import-provider-file").setInputFiles({
        name: "munich-lod2-25832.city.json",
        mimeType: "application/json",
        buffer: Buffer.from(munichLod2Utm, "utf8"),
      });
      const row = p.getByTestId("building-row-cityjson:munich-gable-1");
      await expect(row).toBeVisible();
      await row.click();

      const inspector = p.getByTestId("quality-inspector");
      await expect(inspector).toContainText("EPSG:25832");
      await expect(inspector).toContainText("Roof: gabled, ridge 11 m");
      const meshStatus = p.getByTestId("roof-3d-mesh-status");
      await expect(meshStatus).toBeVisible();
      await expect(meshStatus).toContainText("3D LoD2 roof mesh active (2 surface(s)");
    },
  );

  expect(d.obstacleCount).toBe(1);
  expect(d.state?.center.lat ?? 0).toBeGreaterThan(48.12);
  expect(d.state?.center.lat ?? 0).toBeLessThan(48.15);
  expect(d.state?.center.lon ?? 0).toBeGreaterThan(11.56);
  expect(d.state?.center.lon ?? 0).toBeLessThan(11.59);
  const selected = d.quality.selectedQuality as {
    roof: { has3dMesh: boolean; faceCount: number; ridgeHeight: number } | null;
  } | null;
  expect(selected?.roof).toEqual(
    expect.objectContaining({ has3dMesh: true, faceCount: 2, ridgeHeight: 11 }),
  );
});

test("phase 6: sky view factor (SVF), shaded-facade diffuse/reflected GTI, and annual PVWatts yield", async ({
  page,
}) => {
  const d = await runScenario(
    page,
    "phase6-svf-gti-pv-yield",
    { t: NOON_T, scene: "exposure", zoom: 17 },
    async (p) => {
      const panel = p.getByTestId("analysis-panel");
      await expect(panel).toContainText("Global tilted irradiance (GTI) now:");
      await expect(panel).toContainText("Sky view factor (SVF):");
      await expect(panel).toContainText("kWh/kWp");

      // Switch to North vertical facade at summer noon: direct beam = 0 W/m²,
      // while diffuse + ground-reflected GTI remains positive!
      await p.getByTestId("surface-preset").selectOption("north-facade");
      await expect(panel).toContainText("Direct beam irradiance now: 0.0 W/m²");

      await p.getByTestId("toggle-annual").click();
      const annual = p.getByTestId("annual-panel");
      await expect(annual).toBeVisible();
      await expect(annual).toContainText("Annual global tilted irradiation (GTI):");
      await expect(annual).toContainText("Annual PV specific yield (PVWatts 14% loss):");
    },
  );

  const analysis = d.analysis as {
    visibility: {
      directIrradianceWm2: number;
      diffuseIrradianceWm2: number;
      reflectedIrradianceWm2: number;
      gtiWm2: number;
    };
    exposure: {
      skyViewFactor: number;
      surfaceSkyViewFactor: number;
      specificPvYieldKwhPerKwp: number;
    };
  } | null;
  expect(analysis?.visibility.directIrradianceWm2).toBe(0);
  expect(analysis?.visibility.diffuseIrradianceWm2 ?? 0).toBeGreaterThan(10);
  expect(analysis?.visibility.reflectedIrradianceWm2 ?? 0).toBeGreaterThan(5);
  expect(analysis?.visibility.gtiWm2 ?? 0).toBeGreaterThan(15);
  expect(analysis?.exposure.skyViewFactor ?? 0).toBeGreaterThan(0.5);
  expect(analysis?.exposure.skyViewFactor ?? 2).toBeLessThan(1.0);
  expect(analysis?.exposure.specificPvYieldKwhPerKwp ?? 0).toBeGreaterThan(0.1);
});

test("phase 7: spatial solar & GTI heatmap grid (10x10) renders accessible cell labels with WebGPU/CPU parity", async ({
  page,
}) => {
  const d = await runScenario(
    page,
    "phase7-spatial-solar-heatmap",
    { t: NOON_T, scene: "buildings", zoom: 17 },
    async (p) => {
      await p.getByTestId("toggle-spatial-grid").click();
      const gridPanel = p.getByTestId("spatial-grid-panel");
      await expect(gridPanel).toBeVisible({ timeout: 15_000 });
      await expect(gridPanel).toContainText("Spatial solar heatmap (10×10 cells");

      // Scrubbing time within the same solar day preserves the daily spatial heatmap.
      const slider = p.getByTestId("time-slider");
      const curMs = Number(await slider.inputValue());
      await slider.fill(String(curMs + 60 * 60_000));
      await slider.dispatchEvent("change");
      await expect(gridPanel).toBeVisible();

      // Changing receiving surface orientation invalidates the stale heatmap immediately,
      // and recomputing restores a fresh heatmap for the active parameters.
      await p.getByTestId("surface-preset").selectOption("south-roof-35");
      await expect(gridPanel).toBeHidden();
      await p.getByTestId("surface-preset").selectOption("horizontal");
      await p.getByTestId("toggle-spatial-grid").click();
      await expect(gridPanel).toBeVisible({ timeout: 15_000 });
      await expect(gridPanel).toContainText("Direct sun hours:");
      await expect(gridPanel).toContainText("Compute backend:");
    },
  );

  const sg = d.spatialGrid as {
    backend: "cpu" | "webgpu";
    gpuParity?: { passed: boolean };
    grid: {
      cols: number;
      rows: number;
      cells: readonly { directSunHours: number; globalIrradiationWhPerM2: number }[];
      minDirectSunHours: number;
      maxDirectSunHours: number;
    };
  } | null;
  expect(sg).not.toBeNull();
  expect(sg!.grid.cols).toBe(10);
  expect(sg!.grid.rows).toBe(10);
  expect(sg!.grid.cells).toHaveLength(100);
  expect(sg!.grid.maxDirectSunHours).toBeGreaterThan(sg!.grid.minDirectSunHours);
  if (sg!.backend === "webgpu") {
    expect(sg!.gpuParity?.passed).toBe(true);
  }

  const gridFc = d.gridGeoJson as {
    features: readonly { properties: { label: string; tier: string } }[];
  } | null;
  expect(gridFc?.features).toHaveLength(100);
  expect(gridFc?.features[0]?.properties.label).toMatch(/^\d+\.\dh$/);
  expect(gridFc?.features[0]?.properties.tier).toMatch(/^tier-[0-4]$/);
});
