import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { enuToLonLat } from "@opensun/geometry";
import type { TerrainInput } from "@opensun/shadow-cpu";
import { lonLatToTile, tileKey, tilePixelToLonLat, type DemTile, type ElevationGrid } from "@opensun/terrain";
import { analyzePoint, type PointAnalysisRequest } from "./point-analysis.js";
import { NO_CONFLATION } from "./conflate.js";
import type { LoadedScene, SourceInfo } from "./scene-load.js";

const ORIGIN = { lon: 0, lat: 0 };
const at = (e: number, n: number) => enuToLonLat(ORIGIN, { e, n });

function rect(e0: number, e1: number, n0: number, n1: number): number[][] {
  const corners: [number, number][] = [
    [e0, n0],
    [e1, n0],
    [e1, n1],
    [e0, n1],
  ];
  const ring = corners.map(([e, n]) => {
    const p = at(e, n);
    return [p.lon, p.lat];
  });
  return [...ring, ring[0]!];
}

const SOURCES: readonly SourceInfo[] = [];

/** No obstacles: whenever the sun is up, the point is sunny. */
const SUNNY_SCENE: Scene = { origin: ORIGIN, buildings: [], vegetation: [] };

/**
 * A huge, elevated slab (5 m to 50 m above ground) spanning +-1000 m, centred
 * on the origin. An observer standing at the origin is directly under it: for
 * any sun altitude down to a few degrees, the ray from the observer reaches
 * the slab's underside within a few metres of horizontal travel, long before
 * it could exit the 1000 m footprint — so this blocks the sun at any azimuth,
 * without having to compute the real sun position first.
 */
const SHADED_SCENE: Scene = {
  origin: ORIGIN,
  buildings: [
    {
      id: "slab",
      footprint: { type: "Polygon", coordinates: [rect(-1000, 1000, -1000, 1000)] },
      baseHeight: 5,
      roofHeight: 50,
      heightQuality: "surveyed",
      source: { provider: "test", sourceId: "slab" },
    },
  ],
  vegetation: [],
};

function loadedScene(scene: Scene): LoadedScene {
  return {
    scene,
    buildingCount: scene.buildings.length,
    vegetationCount: scene.vegetation.length,
    heightQuality: { surveyed: scene.buildings.length, explicit: 0, derived: 0, levels: 0, inferred: 0, default: 0 },
    metrics: NO_CONFLATION,
    conflictCount: 0,
    rejectedByProvider: {},
    sources: SOURCES,
    failures: [],
    timingsMs: { buildings: 0, terrain: 0, total: 0 },
  };
}

// Noon UTC at the equator on an equinox-ish date: the sun is well above the horizon.
const NOON_EQUATOR = Date.UTC(2024, 2, 20, 12, 0, 0);

const baseRequest = (loaded: LoadedScene): PointAnalysisRequest => ({
  loaded,
  lon: 0,
  lat: 0,
  timestamp: NOON_EQUATOR,
});

describe("analyzePoint: sunny case", () => {
  it("reports sunny visibility with clear occlusion and echoes intervalMinutes", () => {
    const r = analyzePoint(baseRequest(loadedScene(SUNNY_SCENE)));
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.visibility.sunny).toBe(true);
    expect(r.value.visibility.occlusion.kind).toBe("clear");
    expect(r.value.exposure.intervalMinutes).toBe(5);
    expect(r.value.observerHeightMetres).toBe(1.6);
  });
});

describe("analyzePoint: building-shaded case", () => {
  it("reports the point as shaded by the building", () => {
    const r = analyzePoint(baseRequest(loadedScene(SHADED_SCENE)));
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.visibility.sunny).toBe(false);
    expect(r.value.visibility.occlusion).toMatchObject({ kind: "building", obstacleId: "slab" });
  });
});

describe("analyzePoint: day window and exposure invariants", () => {
  it("day window is exactly 24h and sunnyIntervals sum to directSunHours", () => {
    const r = analyzePoint(baseRequest(loadedScene(SUNNY_SCENE)));
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.day.end - r.value.day.start).toBe(24 * 3_600_000);
    const sumHours = r.value.exposure.sunnyIntervals.reduce(
      (acc, iv) => acc + (iv.end - iv.start) / 3_600_000,
      0,
    );
    expect(sumHours).toBeCloseTo(r.value.exposure.directSunHours, 9);
  });
});

describe("analyzePoint: malformed input", () => {
  it("intervalMinutes <= 0 -> err malformed-input", () => {
    const r = analyzePoint({ ...baseRequest(loadedScene(SUNNY_SCENE)), intervalMinutes: 0 });
    expect(r.ok).toBe(false);
    expect(!r.ok && r.failure.kind).toBe("malformed-input");
  });

  it("negative intervalMinutes -> err malformed-input", () => {
    const r = analyzePoint({ ...baseRequest(loadedScene(SUNNY_SCENE)), intervalMinutes: -5 });
    expect(r.ok).toBe(false);
    expect(!r.ok && r.failure.kind).toBe("malformed-input");
  });

  it("out-of-range lon -> err malformed-input", () => {
    const r = analyzePoint({ ...baseRequest(loadedScene(SUNNY_SCENE)), lon: 200 });
    expect(r.ok).toBe(false);
    expect(!r.ok && r.failure.kind).toBe("malformed-input");
  });

  it("out-of-range lat -> err malformed-input", () => {
    const r = analyzePoint({ ...baseRequest(loadedScene(SUNNY_SCENE)), lat: -95 });
    expect(r.ok).toBe(false);
    expect(!r.ok && r.failure.kind).toBe("malformed-input");
  });
});

describe("analyzePoint: with terrain (Defect 1 regression)", () => {
  // A single small DEM tile — the real-world shape of the bug: a loaded scene
  // whose grid covers a km or two, far short of marchTerrainHorizon's 20 km
  // default. Before the fix, ANY point query with a loaded DEM failed outright
  // because the march walked off the tile and returned err.
  const TERRAIN_Z = 14;
  const TERRAIN_SIZE = 8;
  const terrainHome = lonLatToTile(13.377704, 52.516275, TERRAIN_Z);
  // Pixel centre, away from any tile boundary.
  const TERRAIN_ORIGIN = tilePixelToLonLat(terrainHome, 4, 4, TERRAIN_SIZE);

  function singleTileGrid(elevationMetres: number): ElevationGrid {
    const heights = new Float32Array(TERRAIN_SIZE * TERRAIN_SIZE).fill(elevationMetres);
    const tiles = new Map<string, DemTile>([
      [tileKey(terrainHome.x, terrainHome.y), { width: TERRAIN_SIZE, height: TERRAIN_SIZE, heights }],
    ]);
    return { zoom: TERRAIN_Z, tileSize: TERRAIN_SIZE, tiles };
  }

  const FLAT_SCENE_WITH_TERRAIN: Scene = {
    origin: TERRAIN_ORIGIN,
    buildings: [],
    vegetation: [],
  };

  function loadedSceneWithTerrain(terrain: TerrainInput): LoadedScene {
    return { ...loadedScene(FLAT_SCENE_WITH_TERRAIN), terrain };
  }

  // Noon-ish UTC at ~13.4E in spring: the sun is up locally.
  const NOON_BERLIN = Date.UTC(2024, 2, 20, 11, 0, 0);

  it("succeeds (does not err) when the DEM covers only a small tile", () => {
    const loaded = loadedSceneWithTerrain({ grid: singleTileGrid(500) });
    const r = analyzePoint({
      loaded,
      lon: TERRAIN_ORIGIN.lon,
      lat: TERRAIN_ORIGIN.lat,
      timestamp: NOON_BERLIN,
    });
    expect(r.ok).toBe(true);
  });

  it("carries a data-limitation naming the marched distance when the march is truncated by coverage", () => {
    const loaded = loadedSceneWithTerrain({ grid: singleTileGrid(500) });
    const r = analyzePoint({
      loaded,
      lon: TERRAIN_ORIGIN.lon,
      lat: TERRAIN_ORIGIN.lat,
      timestamp: NOON_BERLIN,
    });
    if (!r.ok) throw new Error(r.failure.detail);
    // The point-in-time visibility march truncated at the tile edge, well
    // short of the 20 km default.
    expect(r.value.visibility.occlusion.kind).not.toBe("terrain");
    const truncation = r.value.failures.find(
      (f) => f.kind === "data-limitation" && f.detail.includes("truncated at"),
    );
    expect(truncation).toBeDefined();
    expect(truncation?.detail).toContain("of 20000 m requested");
  });
});
