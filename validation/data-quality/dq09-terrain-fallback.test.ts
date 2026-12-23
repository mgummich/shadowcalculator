/**
 * DQ-09 — terrain fallback across DEM sources.
 *
 * `loadElevationGridWithFallback` (`packages/terrain/src/source.ts`) tries
 * sources in list order, first success wins — deterministic, no scoring, no
 * racing. When the primary source fails every tile and a later one succeeds,
 * the resulting `TerrainRef` must name the source ACTUALLY used (not the one
 * requested first), and the quality `assumptions` must record that a
 * fallback happened, so a consumer cannot mistake degraded provenance for
 * the primary source's own quality.
 */
import { describe, expect, it } from "vitest";
import { loadElevationGridWithFallback, type DemSource, type LoadElevationGridRequest } from "@opensun/terrain";

const TILE_SIZE = 4;

const PRIMARY: DemSource = {
  id: "primary-dem",
  label: "Primary DEM (always down)",
  encoding: "terrarium",
  tileSize: TILE_SIZE,
  maxZoom: 10,
  urlTemplate: "https://dem-primary.invalid/{z}/{x}/{y}.png",
  attributionUrl: "https://dem-primary.invalid/attribution",
  model: "DTM",
  datasetId: "primary-dtm",
  quality: "authoritative",
};

const SECONDARY: DemSource = {
  ...PRIMARY,
  id: "secondary-dem",
  label: "Secondary DEM (healthy)",
  urlTemplate: "https://dem-secondary.invalid/{z}/{x}/{y}.png",
  attributionUrl: "https://dem-secondary.invalid/attribution",
  datasetId: "secondary-dtm",
  quality: "derived",
};

const decodeImage: LoadElevationGridRequest["decodeImage"] = async () => ({
  width: TILE_SIZE,
  height: TILE_SIZE,
  rgba: new Uint8ClampedArray(TILE_SIZE * TILE_SIZE * 4).fill(0),
});

const fetchImpl: typeof fetch = (async (url: string | URL) => {
  const s = String(url);
  if (s.startsWith("https://dem-primary.invalid/")) {
    return { ok: false, status: 500, text: async () => "primary down" } as unknown as Response;
  }
  return { ok: true, status: 200, arrayBuffer: async () => new Uint8Array([1, 2]).buffer } as unknown as Response;
}) as unknown as typeof fetch;

describe("DQ-09 — DEM fallback: second source used, quality names the fallback", () => {
  it("names the source actually used and records the fallback in assumptions", async () => {
    const bbox = { south: 0, west: 0, north: 0.01, east: 0.01 };
    const r = await loadElevationGridWithFallback({
      bbox,
      zoom: 10,
      fetchImpl,
      decodeImage,
      sources: [PRIMARY, SECONDARY],
    });
    if (!r.ok) throw new Error(r.failure.detail);

    // Expected selected result: the secondary grid was actually loaded.
    expect(r.value.source.id).toBe("secondary-dem");
    // Expected provenance: TerrainRef names the source ACTUALLY used, not PRIMARY.
    expect(r.value.terrainRef.provider).toBe("secondary-dem");
    expect(r.value.terrainRef.datasetId).toBe("secondary-dtm");
    // Expected quality: fallback recorded in assumptions, not silently absorbed.
    expect(r.value.quality.assumptions.some((a) => a.includes("fallback"))).toBe(true);
    expect(r.value.quality.assumptions.some((a) => a.includes("Primary DEM (always down)"))).toBe(true);
    expect(r.value.terrainRef.quality?.assumptions).toEqual(r.value.quality.assumptions);
    // Expected limitation: none beyond the fallback itself (secondary answered every tile).
    expect(r.value.failures).toEqual([]);
  });
});
