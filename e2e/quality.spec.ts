import { expect, test, type Page } from "@playwright/test";
import { runScenario } from "./harness";

/**
 * Targeted e2e for H-UI: the quality/provenance inspector, the quality overlay + legend,
 * terrain provenance, and the failure-mode UX for the quality panel.
 *
 * Tests 1-4 drive the bundled `?scene=quality` verify scene (apps/web/src/verify-scenes.ts):
 * deterministic, no network, exactly like e2e/verify-scenes.spec.ts's other scenarios.
 * Test 5 intercepts the network the same way e2e/failures.spec.ts does — the sandbox has
 * no route to real Overpass/AWS endpoints.
 */

const QUALITY_T = "2026-06-21T10:00:00Z";

test("quality inspector: height value + method + level for a selected building", async ({ page }) => {
  const d = await runScenario(page, "quality-inspector-height", { t: QUALITY_T, scene: "quality", zoom: 18 }, async (p) => {
    await p.getByTestId("building-row-q-derived").click();
    await expect(p.getByTestId("quality-inspector")).toContainText("12 m");
    await expect(p.getByTestId("quality-inspector")).toContainText("method levels");
    await expect(p.getByTestId("quality-inspector")).toContainText("quality derived");
  });
  const selected = d.quality.selectedQuality as {
    id: string;
    height: { value: number; method: string; level: string };
  } | null;
  expect(selected?.id).toBe("q-derived");
  expect(selected?.height).toEqual(
    expect.objectContaining({ value: 12, method: "levels", level: "derived" }),
  );
});

test("quality inspector: a provider conflict names both sources", async ({ page }) => {
  const d = await runScenario(
    page,
    "quality-inspector-conflict",
    { t: QUALITY_T, scene: "quality", zoom: 18 },
    async (p) => {
      await p.getByTestId("building-row-q-conflict").click();
      const warning = p.getByTestId("quality-conflict-warning");
      await expect(warning).toBeVisible();
      await expect(warning).toContainText("osm");
      await expect(warning).toContainText("overture");
    },
  );
  expect(d.quality.conflictCount).toBeGreaterThan(0);
  const selected = d.quality.selectedQuality as { conflicts: readonly { selected: string; alternatives: string[] }[] };
  expect(selected.conflicts).toHaveLength(1);
  expect(selected.conflicts[0]).toEqual(expect.objectContaining({ selected: "osm", alternatives: ["overture"] }));
});

test("quality overlay: toggles on, renders, legend lists the classes in words", async ({ page }) => {
  const d = await runScenario(page, "quality-overlay", { t: QUALITY_T, scene: "quality", zoom: 18 }, async (p) => {
    await expect(p.getByTestId("quality-legend")).toBeHidden();
    await p.getByTestId("quality-overlay-toggle").check();
    const legend = p.getByTestId("quality-legend");
    await expect(legend).toBeVisible();
    for (const word of [
      "Authoritative / explicit",
      "Derived",
      "Inferred / default",
      "Provider conflict",
      "Missing / limited source",
    ]) {
      await expect(legend).toContainText(word);
    }
  });
  expect(d.quality.overlayOn).toBe(true);
  // Overlay is rendering-only: it must not have changed the underlying analysis inputs.
  expect(d.obstacleCount).toBe(5);
});

test("height confidence legend: every tier the pipeline can emit has its own row, and the geometry-derived one is counted", async ({ page }) => {
  // The buildings layer paints by the legacy `heightQuality`, so a tier missing from its
  // colour list would render as the fallback ("Default (unknown)" red) while the legend
  // called it something else. The scene carries one geometry-derived building
  // (CityJSON LoD < 2 extent) precisely so that disagreement cannot pass unnoticed.
  const d = await runScenario(page, "quality-legend-tiers", { t: QUALITY_T, scene: "quality", zoom: 18 }, async (p) => {
    const panel = await p.locator("body").innerText();
    for (const row of [
      "Surveyed: 1",
      "Explicit height: 1",
      "Derived from source geometry: 1",
      "Estimated from storeys: 1",
      "Inferred (guessed): 0",
      "Default (unknown): 1",
    ]) {
      expect(panel, `legend row ${row}`).toContain(row);
    }
    await p.getByTestId("building-row-q-geometry").click();
    const inspector = p.getByTestId("quality-inspector");
    await expect(inspector).toContainText("method geometry-derived");
    await expect(inspector).toContainText("quality derived");
  });
  expect(d.obstacleCount).toBe(5);
  const selected = d.quality.selectedQuality as { id: string; height: { method: string; level: string } } | null;
  expect(selected?.id).toBe("q-geometry");
  expect(selected?.height).toEqual(expect.objectContaining({ method: "geometry-derived", level: "derived" }));
});

test("terrain provenance: model (DTM/DSM/unknown) and resolution", async ({ page }) => {
  const d = await runScenario(page, "quality-terrain-provenance", { t: QUALITY_T, scene: "quality", zoom: 18 }, async (p) => {
    const terrain = p.getByTestId("terrain-provenance");
    await expect(terrain).toContainText("DSM");
    await expect(terrain).toContainText("30 m resolution");
    await expect(terrain).toContainText("EGM96");
    // The DSM double-counting warning must be surfaced verbatim, not summarized away.
    await expect(terrain).toContainText("double-count");
  });
  expect(d.quality.terrainModel).toBe("DSM");
  expect(d.quality.terrainResolutionMetres).toBe(30);
});

test("quality inspector: a ridge above the modelled top is recorded, and the flat-prism limitation is stated", async ({ page }) => {
  const d = await runScenario(page, "quality-inspector-roof", { t: QUALITY_T, scene: "quality", zoom: 18 }, async (p) => {
    await p.getByTestId("building-row-q-authoritative").click();
    const inspector = p.getByTestId("quality-inspector");
    await expect(inspector).toContainText("Roof: hipped");
    await expect(inspector).toContainText("ridge 24 m");
    // The ridge is metadata the engine never casts: the inspector must say that
    // shadows use the flat prism top, not leave the ridge looking modelled.
    await expect(p.getByTestId("roof-flat-prism-limitation")).toContainText("not the ridge (24 m)");
  });
  const selected = d.quality.selectedQuality as { roof: { shape: string; ridgeHeight: number } | null } | null;
  expect(selected?.roof).toEqual(expect.objectContaining({ shape: "hipped", ridgeHeight: 24 }));
});

// --- Deliverable 4: failure-mode UX, driven through real network fixtures --------------

const OVERPASS_URL = "https://overpass-api.de/api/interpreter";
const DEM_URL_GLOB = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/**/*.png";
const BROWSER_NETWORK_LOG = /^Failed to load resource: (net::ERR_FAILED|the server responded with a status of \d+)/;

/** One closed-way building with an explicit height tag, same fixture shape as failures.spec.ts. */
const ONE_BUILDING_WITH_HEIGHT = JSON.stringify({
  elements: [
    { type: "node", id: 1, lon: 11.5756, lat: 48.1372 },
    { type: "node", id: 2, lon: 11.5758, lat: 48.1372 },
    { type: "node", id: 3, lon: 11.5758, lat: 48.1374 },
    { type: "node", id: 4, lon: 11.5756, lat: 48.1374 },
    { type: "way", id: 10, nodes: [1, 2, 3, 4, 1], tags: { building: "yes", height: "12" } },
  ],
});

async function loadDataHere(page: Page): Promise<void> {
  await page.getByTestId("load-data").click();
  await expect(page.getByTestId("load-data")).toBeEnabled({ timeout: 15_000 });
}

test("failure mode: DEM fails alongside a successful OSM load — quality panel still works", async ({ page }) => {
  await page.route(OVERPASS_URL, (route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: ONE_BUILDING_WITH_HEIGHT }),
  );
  await page.route(DEM_URL_GLOB, (route) => route.abort("failed"));

  const d = await runScenario(
    page,
    "quality-failure-dem-abort",
    { t: QUALITY_T },
    async (p) => {
      await loadDataHere(p);
      // The valid provider's data must still be usable: its building is selectable and
      // shows real quality/provenance, not an empty or crashed panel.
      // The conflation seam gives OSM candidates the id `osm:<type>/<id>` (packages/provider-osm's
      // `PROVIDER`:`osmId`), and a single OSM candidate with no other provider to merge with keeps it.
      await p.getByTestId("building-row-osm:way/10").click();
      const inspector = p.getByTestId("quality-inspector");
      await expect(inspector).toContainText("12 m");
      await expect(inspector).toContainText("method explicit-tag");
      const panel = await p.locator("body").innerText();
      // The failed provider is a clearly-labelled limitation, never a silent empty result.
      expect(panel).toMatch(/AWS Terrain Tiles \(Mapzen\/Terrarium\).*failed/s);
    },
    [BROWSER_NETWORK_LOG],
  );
  expect(d.obstacleCount, "the successful provider's building must still render").toBe(1);
  expect(d.terrainStatus).toContain("failed");
  expect((d.quality.selectedQuality as { id: string } | null)?.id).toBe("osm:way/10");
});
