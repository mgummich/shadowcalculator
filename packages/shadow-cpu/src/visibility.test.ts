import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { enuToLonLat, lonLatToEnu } from "@opensun/geometry";
import { decodeDemPixel, tileKey, tilePixelToLonLat, type DemTile, type ElevationGrid } from "@opensun/terrain";
import { pointSunVisibility, SUNNY_TRANSMISSION_THRESHOLD } from "./visibility.js";

const ORIGIN = { lon: 0, lat: 0 };

/** lon/lat of a local ENU offset from the scene origin. */
const at = (e: number, n: number) => enuToLonLat(ORIGIN, { e, n });

/** Closed GeoJSON ring for the ENU rectangle [e0,e1] x [n0,n1]. */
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

/** A 10 m cube centred on the scene origin: footprint 10x10 m, roof at 10 m. */
const CUBE_SCENE: Scene = {
  origin: ORIGIN,
  buildings: [
    {
      id: "cube",
      footprint: { type: "Polygon", coordinates: [rect(-5, 5, -5, 5)] },
      baseHeight: 0,
      roofHeight: 10,
      heightQuality: "surveyed",
      source: { provider: "test", sourceId: "cube" },
    },
  ],
  vegetation: [],
};

/** Sun at exactly 45 deg altitude, due south (azimuth 0 = north, clockwise). */
const SUN_45_SOUTH = { altitudeRad: Math.PI / 4, azimuthRad: Math.PI };

function visibility(scene: Scene, e: number, n: number, height: number, sun = SUN_45_SOUTH) {
  const p = at(e, n);
  const r = pointSunVisibility(scene, { ...p, heightAboveGround: height }, sun);
  if (!r.ok) throw new Error(`unexpected failure: ${r.failure.detail}`);
  return r.value;
}

describe("10 m cube, sun at 45 deg due south (analytic)", () => {
  // tan(45 deg) = 1, so a 10 m roof casts exactly 10 m of shadow northward from
  // the north wall at n = +5 m. The shadow boundary is therefore n = +15 m.
  it("is shaded 9 m north of the north wall", () => {
    const v = visibility(CUBE_SCENE, 0, 14, 0);
    expect(v.sunny).toBe(false);
    expect(v.occlusion).toEqual({ kind: "building", obstacleId: "cube" });
    expect(v.attenuation).toBe(0);
  });

  it("is lit 11 m north of the north wall", () => {
    const v = visibility(CUBE_SCENE, 0, 16, 0);
    expect(v.sunny).toBe(true);
    expect(v.occlusion).toEqual({ kind: "clear" });
    expect(v.attenuation).toBe(1);
  });

  it("puts the shadow boundary at exactly 10 m north of the north wall", () => {
    // Bisect the lit/shaded transition and compare with the derived n = 15 m.
    let shaded = 14;
    let lit = 16;
    for (let i = 0; i < 60; i++) {
      const mid = (shaded + lit) / 2;
      if (visibility(CUBE_SCENE, 0, mid, 0).sunny) lit = mid;
      else shaded = mid;
    }
    expect((shaded + lit) / 2).toBeCloseTo(15, 6);
  });

  it("lights a point on the roof (a building never shades its own roof)", () => {
    const v = visibility(CUBE_SCENE, 0, 0, 10);
    expect(v.sunny).toBe(true);
    expect(v.occlusion).toEqual({ kind: "clear" });
  });

  it("shades a point just below the roof", () => {
    expect(visibility(CUBE_SCENE, 0, 0, 9).sunny).toBe(false);
  });
});

describe("sun below the horizon", () => {
  it("reports sun-below-horizon, not shade, in the open and under a building", () => {
    const night = { altitudeRad: -0.2, azimuthRad: Math.PI };
    for (const [e, n] of [[0, 14], [0, 16], [0, 0]] as const) {
      const v = visibility(CUBE_SCENE, e, n, 0, night);
      expect(v.occlusion).toEqual({ kind: "sun-below-horizon" });
      expect(v.sunny).toBe(false);
      expect(v.attenuation).toBe(0);
    }
  });

  it("uses a real timestamp too (midnight UTC at lon 0)", () => {
    const p = at(0, 16);
    const r = pointSunVisibility(
      CUBE_SCENE,
      { ...p, heightAboveGround: 0 },
      Date.UTC(2024, 2, 20, 0, 0, 0),
    );
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.occlusion.kind).toBe("sun-below-horizon");
    expect(r.value.sun.altitudeRad).toBeLessThan(0);
  });
});

describe("vegetation attenuates instead of blocking", () => {
  const canopy = (id: string, direct: number): Scene => ({
    origin: ORIGIN,
    buildings: [],
    vegetation: [
      {
        id,
        // South of the observer and overhead of the 45 deg beam, which runs
        // from (0,0,0) towards decreasing n and increasing u at 1:1.
        geometry: { type: "Polygon", coordinates: [rect(-20, 20, -20, -1)] },
        baseHeight: 2,
        topHeight: 10,
        transmission: { direct },
        source: { provider: "test", sourceId: id },
      },
    ],
  });

  it("passes 5 % of the beam and reads as shaded under the documented threshold", () => {
    const v = visibility(canopy("tree", 0.05), 0, 0, 0);
    expect(v.occlusion).toEqual({ kind: "vegetation", obstacleIds: ["tree"] });
    expect(v.attenuation).toBeCloseTo(0.05, 12);
    expect(v.sunny).toBe(false);
    expect(v.attenuation).toBeLessThan(SUNNY_TRANSMISSION_THRESHOLD);
  });

  it("does not block at all at transmission 1.0", () => {
    const v = visibility(canopy("tree", 1), 0, 0, 0);
    expect(v.occlusion).toEqual({ kind: "clear" });
    expect(v.attenuation).toBe(1);
    expect(v.sunny).toBe(true);
  });

  it("multiplies the transmission of two overlapping canopies", () => {
    const a = canopy("a", 0.8).vegetation[0]!;
    const b = { ...canopy("b", 0.8).vegetation[0]!, id: "b" };
    const v = visibility({ origin: ORIGIN, buildings: [], vegetation: [b, a] }, 0, 0, 0);
    expect(v.occlusion).toEqual({ kind: "vegetation", obstacleIds: ["a", "b"] });
    expect(v.attenuation).toBeCloseTo(0.64, 12);
    expect(v.sunny).toBe(true); // 0.64 >= 0.5
  });
});

describe("terrain horizon", () => {
  // A 60 m ridge 150-250 m due north of the observer. At 200 m its altitude is
  // atan(60/200) = 16.7 deg, so a 10 deg sun is hidden and a 30 deg sun is not.
  const ZOOM = 16;
  const TILE_SIZE = 64;

  function ridgeGrid(): ElevationGrid {
    const n = 2 ** ZOOM;
    const x0 = Math.floor(((ORIGIN.lon + 180) / 360) * n);
    const latRad = (ORIGIN.lat * Math.PI) / 180;
    const y0 = Math.floor(
      ((1 - Math.log(Math.tan(latRad) + 1 / Math.cos(latRad)) / Math.PI) / 2) * n,
    );
    const tiles = new Map<string, DemTile>();
    for (let dy = -1; dy <= 1; dy++) {
      for (let dx = -1; dx <= 1; dx++) {
        const tx = x0 + dx;
        const ty = y0 + dy;
        const heights = new Float32Array(TILE_SIZE * TILE_SIZE);
        for (let py = 0; py < TILE_SIZE; py++) {
          for (let px = 0; px < TILE_SIZE; px++) {
            const ll = tilePixelToLonLat({ z: ZOOM, x: tx, y: ty }, px, py, TILE_SIZE);
            const north = lonLatToEnu(ORIGIN, ll).n;
            heights[py * TILE_SIZE + px] = north >= 150 && north <= 250 ? 60 : 0;
          }
        }
        tiles.set(tileKey(tx, ty), { width: TILE_SIZE, height: TILE_SIZE, heights });
      }
    }
    return { zoom: ZOOM, tileSize: TILE_SIZE, tiles };
  }

  const EMPTY: Scene = { origin: ORIGIN, buildings: [], vegetation: [] };
  const terrain = { grid: ridgeGrid(), stepMetres: 10, maxDistanceMetres: 400 };
  const observer = { lon: ORIGIN.lon, lat: ORIGIN.lat, heightAboveGround: 1.5 };

  it("blocks a 10 deg sun in the ridge azimuth", () => {
    const r = pointSunVisibility(EMPTY, observer, { altitudeRad: 10 * (Math.PI / 180), azimuthRad: 0 }, terrain);
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.occlusion.kind).toBe("terrain");
    expect(r.value.sunny).toBe(false);
    if (r.value.occlusion.kind === "terrain") {
      expect(r.value.occlusion.horizonAltitudeRad * (180 / Math.PI)).toBeGreaterThan(15);
    }
  });

  it("does not block a 30 deg sun", () => {
    const r = pointSunVisibility(EMPTY, observer, { altitudeRad: 30 * (Math.PI / 180), azimuthRad: 0 }, terrain);
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.occlusion).toEqual({ kind: "clear" });
    expect(r.value.sunny).toBe(true);
  });

  it("does not block a 10 deg sun in an azimuth without the ridge", () => {
    const r = pointSunVisibility(EMPTY, observer, { altitudeRad: 10 * (Math.PI / 180), azimuthRad: Math.PI }, terrain);
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.occlusion).toEqual({ kind: "clear" });
  });

  it("fails rather than assuming flat ground where the DEM has a hole", () => {
    const holed: ElevationGrid = { ...terrain.grid, tiles: new Map() };
    const r = pointSunVisibility(EMPTY, observer, SUN_45_SOUTH, { ...terrain, grid: holed });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.failure.kind).toBe("data-limitation");
  });

  it("reports the missing-DEM limitation when no terrain is supplied", () => {
    const v = visibility(CUBE_SCENE, 0, 16, 0);
    expect(v.limitations.some((l) => l.kind === "data-limitation" && l.detail.includes("no DEM"))).toBe(true);
  });

  it("forwards the DEM's own quality caveats into the answer, not just the provenance panel", () => {
    // A DSM (or an unclassified mosaic) already contains buildings and canopy, so sampling
    // it as bare ground double-counts them. That caveat is authored in @opensun/terrain's
    // `buildDemQuality` and must reach every result that used the DEM.
    const caveat = "SYNTHETIC-CAVEAT: terrain surface model is unknown";
    const scene: Scene = {
      ...CUBE_SCENE,
      terrain: {
        provider: "test",
        datasetId: "test-dem",
        resolutionMetres: 30,
        model: "unknown",
        quality: { level: "derived", issues: ["coarse-terrain"], sources: [{ provider: "test" }], assumptions: [caveat] },
      },
    };
    const v = pointSunVisibility(scene, observer, SUN_45_SOUTH, terrain);
    if (!v.ok) throw new Error(v.failure.detail);
    expect(v.value.limitations.some((l) => l.kind === "data-limitation" && l.detail === caveat)).toBe(true);

    // A scene declaring the model but carrying no quality block still gets one: a DSM
    // answer must never be silent about the double-count.
    const noQuality: Scene = {
      ...CUBE_SCENE,
      terrain: { provider: "test", datasetId: "t", resolutionMetres: 30, model: "DSM" },
    };
    const q = pointSunVisibility(noQuality, observer, SUN_45_SOUTH, terrain);
    if (!q.ok) throw new Error(q.failure.detail);
    expect(q.value.limitations.some((l) => l.detail.includes("surface model is DSM"))).toBe(true);

    // Bare earth is not caveated.
    const bare: Scene = { ...CUBE_SCENE, terrain: { provider: "test", datasetId: "t", resolutionMetres: 30, model: "DTM" } };
    const b = pointSunVisibility(bare, observer, SUN_45_SOUTH, terrain);
    if (!b.ok) throw new Error(b.failure.detail);
    expect(b.value.limitations).toEqual([]);
  });

  it("uses the DEM decoder's own elevations unchanged", () => {
    // Guards the fixture, not the engine: Terrarium 0 m must decode to 0 m.
    expect(decodeDemPixel("terrarium", 128, 0, 0)).toBe(0);
  });
});

describe("determinism", () => {
  const canopy = (id: string, direct: number) => ({
    id,
    geometry: { type: "Polygon" as const, coordinates: [rect(-20, 20, 20, 38)] },
    baseHeight: 2,
    topHeight: 10,
    transmission: { direct },
    source: { provider: "test", sourceId: id },
  });
  const scene: Scene = {
    origin: ORIGIN,
    buildings: [
      CUBE_SCENE.buildings[0]!,
      { ...CUBE_SCENE.buildings[0]!, id: "acube" },
    ],
    vegetation: [canopy("t2", 0.4), canopy("t1", 0.9)],
  };
  const permuted: Scene = {
    ...scene,
    buildings: [...scene.buildings].reverse(),
    vegetation: [...scene.vegetation].reverse(),
  };

  it("picks the same blocking building from two coincident ones", () => {
    const a = JSON.stringify(visibility(scene, 0, 14, 0));
    expect(JSON.stringify(visibility(permuted, 0, 14, 0))).toBe(a);
    expect(JSON.parse(a).occlusion).toEqual({ kind: "building", obstacleId: "acube" });
  });

  it("is byte-identical across repeated runs and permuted obstacle order", () => {
    const a = JSON.stringify(visibility(scene, 0, 40, 0));
    expect(JSON.stringify(visibility(scene, 0, 40, 0))).toBe(a);
    expect(JSON.stringify(visibility(permuted, 0, 40, 0))).toBe(a);
    expect(JSON.parse(a).occlusion.obstacleIds).toEqual(["t1", "t2"]);
    expect(JSON.parse(a).attenuation).toBeCloseTo(0.36, 12);
  });
});
