import { deflateSync } from "node:zlib";
import { expect, test } from "@playwright/test";
import { DEM_URL_GLOB, OVERPASS_URL, runScenario } from "./harness";

const NOON_T = "2026-06-21T11:20:00Z";

/** Build a valid 256x256 RGB PNG encoding a constant Terrarium elevation (~514 m: R=128, G=2, B=0). */
function buildTerrariumPng256(): Buffer {
  const crcTable = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    crcTable[n] = c >>> 0;
  }
  const crc32 = (buf: Buffer): number => {
    let c = 0xffffffff;
    for (let byte of buf) {
      c = (crcTable[(c ^ byte) & 0xff] ?? 0) ^ (c >>> 8);
    }
    return (c ^ 0xffffffff) >>> 0;
  };
  const chunk = (type: string, data: Buffer): Buffer => {
    const len = Buffer.alloc(4);
    len.writeUInt32BE(data.length, 0);
    const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(body), 0);
    return Buffer.concat([len, body, crc]);
  };

  const width = 256;
  const height = 256;
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // RGB
  const rowBytes = 1 + width * 3;
  const raw = Buffer.alloc(height * rowBytes);
  for (let y = 0; y < height; y++) {
    const base = y * rowBytes;
    raw[base] = 0; // filter None
    for (let x = 0; x < width; x++) {
      const p = base + 1 + x * 3;
      raw[p] = 128;
      raw[p + 1] = 2;
      raw[p + 2] = 0;
    }
  }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const FLAT_TERRARIUM_PNG = buildTerrariumPng256();

const MOCK_OVERPASS_MARIENPLATZ = JSON.stringify({
  elements: [
    { type: "node", id: 901, lon: 11.5759, lat: 48.137 },
    { type: "node", id: 902, lon: 11.5763, lat: 48.137 },
    { type: "node", id: 903, lon: 11.5763, lat: 48.1373 },
    { type: "node", id: 904, lon: 11.5759, lat: 48.1373 },
    {
      type: "way",
      id: 9001,
      nodes: [901, 902, 903, 904, 901],
      tags: { building: "civic", height: "21" },
    },
  ],
});

const MOCK_PVGIS_SARAH3 = JSON.stringify({
  inputs: {
    location: { latitude: 48.1372, longitude: 11.5756, elevation: 519 },
    meteo_data: { radiation_db: "PVGIS-SARAH3" },
  },
  outputs: {
    monthly: [
      { year: 2020, month: 1, "H(h)_m": 34.0, Kd: 0.64 },
      { year: 2020, month: 2, "H(h)_m": 56.0, Kd: 0.57 },
      { year: 2020, month: 3, "H(h)_m": 102.0, Kd: 0.49 },
      { year: 2020, month: 4, "H(h)_m": 144.0, Kd: 0.44 },
      { year: 2020, month: 5, "H(h)_m": 168.0, Kd: 0.46 },
      { year: 2020, month: 6, "H(h)_m": 178.0, Kd: 0.45 },
      { year: 2020, month: 7, "H(h)_m": 182.0, Kd: 0.43 },
      { year: 2020, month: 8, "H(h)_m": 154.0, Kd: 0.45 },
      { year: 2020, month: 9, "H(h)_m": 114.0, Kd: 0.48 },
      { year: 2020, month: 10, "H(h)_m": 69.0, Kd: 0.55 },
      { year: 2020, month: 11, "H(h)_m": 38.0, Kd: 0.63 },
      { year: 2020, month: 12, "H(h)_m": 28.0, Kd: 0.67 },
    ],
  },
});

const MOCK_CANOPY_GRID = JSON.stringify({
  type: "CanopyHeightGrid",
  south: 48.1369,
  west: 11.5752,
  north: 48.1375,
  east: 11.576,
  cols: 2,
  rows: 2,
  deciduous: true,
  heights: [13.5, 0.0, 9.0, 11.5],
});

test("tracks 1 & 3: address geocoding, local civil timezone, 3D sun-path compass, and viewport auto-stream", async ({
  page,
}) => {
  await page.route("https://nominatim.openstreetmap.org/search*", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify([
        {
          display_name: "Marienplatz, Altstadt, München, Bayern",
          lat: "48.137154",
          lon: "11.576124",
        },
      ]),
    }),
  );
  await page.route(OVERPASS_URL, (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: MOCK_OVERPASS_MARIENPLATZ,
    }),
  );
  await page.route(DEM_URL_GLOB, (route) =>
    route.fulfill({
      status: 200,
      contentType: "image/png",
      body: FLAT_TERRARIUM_PNG,
    }),
  );

  const d = await runScenario(
    page,
    "shadowmap-search-sunpath-autostream",
    { t: "2026-06-21T10:00:00Z", lat: 48.0, lon: 11.0, zoom: 5 },
    async (p) => {
      // Switch timezone readout to Central European Summer Time (UTC+02:00).
      await p.getByTestId("timezone-select").selectOption("120");
      await expect(p.getByTestId("local-time-readout")).toContainText(
        "Local civil: 2026-06-21 12:00 (UTC+02:00)",
      );

      // Enable 3D sun-path compass & solstice arcs.
      await p.getByTestId("toggle-sun-path").check();
      const summary = p.getByTestId("sun-path-summary");
      await expect(summary).toBeVisible();
      await expect(summary).toContainText("Sunrise");
      await expect(summary).toContainText("Noon");
      await expect(summary).toContainText("Sunset");

      // Open Search & Layers studio panel, enable viewport auto-stream, and geocode Marienplatz.
      await p.getByTestId("search-layers-panel").locator("summary").click();
      await p.getByTestId("toggle-auto-stream").check();
      await p.getByTestId("address-search").fill("Marienplatz München");
      await p.getByTestId("address-search-btn").click();

      const hit = p.getByTestId("address-hit-0");
      await expect(hit).toBeVisible();
      await expect(hit).toContainText("Marienplatz");
      await hit.click();

      // Selecting the geocoded hit flies to zoom 17 and auto-streams Overpass + DEM without clicking "Load data here".
      await expect(p.getByTestId("building-row-osm:way/9001")).toBeVisible({
        timeout: 15_000,
      });

      // Toggle 3D terrain relief + 45° tilt cleanly against real decoded Terrarium DEM tiles.
      await p.getByTestId("toggle-terrain-3d").check();
    },
  );

  expect(d.obstacleCount).toBe(1);
  expect(d.state?.center.lat).toBeCloseTo(48.137154, 4);
  expect(d.state?.center.lon).toBeCloseTo(11.576124, 4);
});

test("tracks 2 & 5: digital twin sandbox, Wavefront .obj 3D massing import, and 3D roof & facade solar potential", async ({
  page,
}) => {
  const pyramidObj = [
    "# Proposed 3D architectural pyramid massing (local ENU metres)",
    "v -7 -7 0",
    "v 7 -7 0",
    "v 7 7 0",
    "v -7 7 0",
    "v 0 0 15",
    "f 1 2 5",
    "f 2 3 5",
    "f 3 4 5",
    "f 4 1 5",
  ].join("\n");

  const d = await runScenario(
    page,
    "shadowmap-sandbox-obj-3d-solar",
    { t: NOON_T, scene: "buildings", zoom: 17 },
    async (p) => {
      // Open Digital Twin Sandbox and add a proposed 3D gabled building + deciduous tree.
      await p.getByTestId("sandbox-panel").locator("summary").click();
      await p.getByTestId("sandbox-add-building").click();
      await expect(p.getByTestId("sandbox-status")).toContainText(
        "Added proposed 3D building",
      );

      await p.getByTestId("sandbox-add-tree").click();
      await expect(p.getByTestId("sandbox-status")).toContainText(
        "Added proposed tree",
      );

      // Import a custom 3D Wavefront .obj architectural massing mesh.
      await p.getByTestId("import-provider-file").setInputFiles({
        name: "proposed-pyramid.obj",
        mimeType: "text/plain",
        buffer: Buffer.from(pyramidObj, "utf8"),
      });

      const objBtn = p.locator('[data-building-id^="sandbox:obj-"]').first();
      await expect(objBtn).toBeVisible();
      await objBtn.click();
      await expect(p.getByTestId("roof-3d-mesh-status")).toContainText(
        "3D LoD2 roof mesh active",
      );

      // Compute 3D roof & facade solar potential for the selected 3D massing building.
      await p.getByTestId("toggle-surface-solar").click();
      const solarPanel = p.getByTestId("surface-solar-panel");
      await expect(solarPanel).toBeVisible();
      await expect(solarPanel).toContainText("3D roof & facade solar");
      await expect(solarPanel).toContainText("Roof GTI");
      await expect(solarPanel).toContainText("PV");

      // Override height of an existing scene building via sandbox.
      await p.locator('[data-building-id^="sandbox:bldg-"]').first().click();
      await p.getByTestId("sandbox-override-height").fill("22");
      await p.getByTestId("sandbox-apply-height").click();
      await expect(p.getByTestId("sandbox-status")).toContainText("22.0 m");
    },
  );

  expect(d.obstacleCount).toBeGreaterThanOrEqual(4);
});

test("tracks 4 & 6: open Canopy Height Model catalog fetch and EU JRC PVGIS TMY climate-adjusted annual yield", async ({
  page,
}) => {
  await page.route("https://example.org/chm*", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: MOCK_CANOPY_GRID,
    }),
  );
  await page.route("https://re.jrc.ec.europa.eu/api/v5_3/MRcalc*", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: MOCK_PVGIS_SARAH3,
    }),
  );

  await runScenario(
    page,
    "shadowmap-canopy-pvgis-climate",
    { t: NOON_T, scene: "exposure", zoom: 17 },
    async (p) => {
      // Track 4: Fetch open Canopy Height Model catalog for current viewport bbox.
      await p.getByTestId("search-layers-panel").locator("summary").click();
      await p.getByTestId("catalog-preset").selectOption("custom");
      await p
        .getByTestId("catalog-url-input")
        .fill("https://example.org/chm?bbox={west},{south},{east},{north}");
      await p.getByTestId("fetch-catalog-btn").click();

      await expect(p.getByTestId("catalog-status")).toContainText(
        "Catalog merged:",
      );
      await expect(p.getByTestId("vegetation-quality")).toContainText(
        "canopy-chm",
      );
      await expect(p.getByTestId("vegetation-quality")).toContainText(
        "geometry derived",
      );
      await expect(p.getByTestId("attribution")).toContainText(
        "Meta/WRI Global Canopy Height",
      );

      // Track 6: Open Annual Solar Summary in clear-sky mode, then apply EU JRC PVGIS TMY calibration.
      await p.getByTestId("toggle-annual").click();
      const annual = p.getByTestId("annual-panel");
      await expect(annual).toBeVisible();
      await expect(annual).toContainText("Clear-sky upper-bound envelope");

      const clearText = await annual.innerText();
      const clearMatch = /Annual PV specific yield \(PVWatts 14% loss\): (\d+) kWh\/kWp/.exec(
        clearText,
      );
      const clearYield = Number(clearMatch?.[1] ?? 0);
      expect(clearYield).toBeGreaterThan(400);

      await p.getByTestId("load-pvgis-climate").click();
      await expect(annual).toContainText("Climate model: PVGIS-SARAH3");

      const tmyText = await annual.innerText();
      const tmyMatch = /Annual PV specific yield \(PVWatts 14% loss\): (\d+) kWh\/kWp/.exec(
        tmyText,
      );
      const tmyYield = Number(tmyMatch?.[1] ?? 0);
      expect(tmyYield).toBeGreaterThan(100);
      expect(tmyYield).toBeLessThan(clearYield);
    },
  );
});
