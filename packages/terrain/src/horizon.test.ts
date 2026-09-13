import { lonLatToEnu } from "@opensun/geometry";
import { describe, expect, it } from "vitest";
import type { DemTile } from "./dem.js";
import { type ElevationGrid, tileKey } from "./grid.js";
import {
  DEFAULT_REFRACTION_COEFFICIENT,
  EARTH_RADIUS_M,
  curvatureDrop,
  isSunBlockedByTerrain,
  marchTerrainHorizon,
} from "./horizon.js";
import { lonLatToTile, tilePixelToLonLat } from "./tile.js";

const Z = 14;
const SIZE = 8;
const DEG = Math.PI / 180;

const home = lonLatToTile(13.377704, 52.516275, Z);
/** Observer sits exactly on a pixel centre, so the north-south weight is zero. */
const observer = tilePixelToLonLat(home, 0, 4, SIZE);

/** Grid whose elevation depends only on the eastward offset from the observer. */
function eastwardGrid(heightAtEast: (eastMetres: number) => number): ElevationGrid {
  const tiles = new Map<string, DemTile>();
  for (let tx = home.x - 1; tx <= home.x + 4; tx++) {
    for (let ty = home.y - 1; ty <= home.y + 1; ty++) {
      const heights = new Float32Array(SIZE * SIZE);
      for (let py = 0; py < SIZE; py++) {
        for (let px = 0; px < SIZE; px++) {
          const p = tilePixelToLonLat({ z: Z, x: tx, y: ty }, px, py, SIZE);
          heights[py * SIZE + px] = heightAtEast(lonLatToEnu(observer, p).e);
        }
      }
      tiles.set(tileKey(tx, ty), { width: SIZE, height: SIZE, heights });
    }
  }
  return { zoom: Z, tileSize: SIZE, tiles };
}

const EAST = Math.PI / 2;

describe("curvature and refraction drop", () => {
  it("matches (1 - k) d^2 / (2R) at 1, 10 and 50 km", () => {
    for (const d of [1000, 10000, 50000]) {
      expect(curvatureDrop(d)).toBeCloseTo(
        ((1 - DEFAULT_REFRACTION_COEFFICIENT) * d * d) / (2 * EARTH_RADIUS_M),
        12,
      );
    }
  });

  it("has the documented magnitudes", () => {
    expect(curvatureDrop(1000)).toBeCloseTo(0.0683, 4);
    expect(curvatureDrop(10000)).toBeCloseTo(6.828, 3);
    expect(curvatureDrop(50000)).toBeCloseTo(170.7, 1);
    // Uncorrected geometric drop, k = 0.
    expect(curvatureDrop(10000, 0)).toBeCloseTo(7.848, 3);
    expect(curvatureDrop(50000, 0)).toBeCloseTo(196.2, 1);
  });
});

describe("horizon march", () => {
  it("recovers the exact slope angle of a linear ramp", () => {
    const grid = eastwardGrid((e) => (e > 0 ? Math.tan(5 * DEG) * e : 0));
    const r = marchTerrainHorizon(grid, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 0,
      azimuthRad: EAST,
      maxDistanceMetres: 2000,
      stepMetres: 50,
      applyCurvature: false,
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.horizonAltitudeRad / DEG).toBeCloseTo(5, 3);
    expect(isSunBlockedByTerrain(r.value, 4 * DEG)).toBe(true);
    expect(isSunBlockedByTerrain(r.value, 6 * DEG)).toBe(false);
  });

  it("reports the sampling parameters it used", () => {
    const grid = eastwardGrid(() => 0);
    const r = marchTerrainHorizon(grid, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 2,
      azimuthRad: EAST,
      maxDistanceMetres: 1000,
      stepMetres: 25,
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.stepMetres).toBe(25);
    expect(r.value.maxDistanceMetres).toBe(1000);
    expect(r.value.sampleCount).toBe(40);
    expect(r.value.applyCurvature).toBe(true);
    expect(r.value.refractionCoefficient).toBe(DEFAULT_REFRACTION_COEFFICIENT);
    expect(r.value.observerElevationMetres).toBeCloseTo(2, 6);
    // Flat ground, eye 2 m up: the horizon is slightly below horizontal.
    expect(r.value.horizonAltitudeRad).toBeLessThan(0);
  });

  it("a 100 m ridge at ~1 km blocks a low sun and lets a higher one through", () => {
    const grid = eastwardGrid((e) => (e >= 900 && e <= 1100 ? 100 : 0));
    const r = marchTerrainHorizon(grid, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 0,
      azimuthRad: EAST,
      maxDistanceMetres: 3000,
      stepMetres: 25,
      applyCurvature: false,
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    const lower = Math.atan2(100, 1100);
    const upper = Math.atan2(100, 900);
    expect(r.value.horizonAltitudeRad).toBeGreaterThan(lower);
    expect(r.value.horizonAltitudeRad).toBeLessThan(upper);
    expect(r.value.horizonDistanceMetres).toBeGreaterThan(800);
    expect(r.value.horizonDistanceMetres).toBeLessThan(1200);
    expect(isSunBlockedByTerrain(r.value, lower - 0.5 * DEG)).toBe(true);
    expect(isSunBlockedByTerrain(r.value, upper + 1 * DEG)).toBe(false);
  });

  it("curvature lowers a distant horizon by the documented drop", () => {
    const grid = eastwardGrid((e) => (e >= 4000 ? 100 : 0));
    const common = {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 0,
      azimuthRad: EAST,
      maxDistanceMetres: 6000,
      stepMetres: 100,
    } as const;
    const flat = marchTerrainHorizon(grid, { ...common, applyCurvature: false });
    const curved = marchTerrainHorizon(grid, { ...common, applyCurvature: true });
    expect(flat.ok && curved.ok).toBe(true);
    if (!flat.ok || !curved.ok) return;
    expect(curved.value.horizonAltitudeRad).toBeLessThan(flat.value.horizonAltitudeRad);
    // Same sample sets both horizons, so the altitude difference is exactly the drop.
    const d = curved.value.horizonDistanceMetres;
    expect(flat.value.horizonDistanceMetres).toBe(d);
    const drop =
      (Math.tan(flat.value.horizonAltitudeRad) - Math.tan(curved.value.horizonAltitudeRad)) * d;
    expect(drop).toBeCloseTo(curvatureDrop(d), 6);
  });

  it("stops at a DEM hole along the ray and reports truncation, not an error", () => {
    // home.x+1 covers roughly 500..900 m east at z=14 near Berlin; the hole
    // truncates the march well short of the 3000 m requested.
    const grid = eastwardGrid(() => 0);
    const holed: ElevationGrid = {
      ...grid,
      tiles: new Map([...grid.tiles].filter(([k]) => k !== tileKey(home.x + 1, home.y))),
    };
    const r = marchTerrainHorizon(holed, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 1.5,
      azimuthRad: EAST,
      maxDistanceMetres: 3000,
      stepMetres: 50,
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.truncation).toBeDefined();
    expect(r.value.truncation?.kind).toBe("data-limitation");
    expect(r.value.truncation?.detail).toContain("3000 m requested");
    // Marched distance is strictly less than what was requested.
    expect(r.value.sampleCount * r.value.stepMetres).toBeLessThan(3000);
  });

  it("does not truncate when the march stays fully inside coverage", () => {
    const grid = eastwardGrid(() => 0);
    const r = marchTerrainHorizon(grid, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 1.5,
      azimuthRad: EAST,
      maxDistanceMetres: 500,
      stepMetres: 50,
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.truncation).toBeUndefined();
    expect(r.value.sampleCount).toBe(10);
  });

  it("still errs on a genuinely malformed tile (size mismatch), not a truncation", () => {
    const grid = eastwardGrid(() => 0);
    const badTile = grid.tiles.get(tileKey(home.x + 1, home.y))!;
    const malformed: ElevationGrid = {
      ...grid,
      tiles: new Map([...grid.tiles]).set(tileKey(home.x + 1, home.y), {
        ...badTile,
        width: SIZE + 1,
      }),
    };
    const r = marchTerrainHorizon(malformed, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 1.5,
      azimuthRad: EAST,
      maxDistanceMetres: 3000,
      stepMetres: 50,
    });
    expect(r.ok).toBe(false);
    if (r.ok) return;
    expect(r.failure.kind).toBe("malformed-input");
  });

  it("is deterministic: identical inputs give identical output", () => {
    const grid = eastwardGrid((e) => Math.sin(e / 300) * 40);
    const opts = {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 1.7,
      azimuthRad: EAST,
      maxDistanceMetres: 2000,
      stepMetres: 30,
    } as const;
    expect(marchTerrainHorizon(grid, opts)).toEqual(marchTerrainHorizon(grid, opts));
  });

  it("samples exactly step, 2*step, ... even when the step does not divide evenly", () => {
    const grid = eastwardGrid(() => 0);
    const r = marchTerrainHorizon(grid, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 0,
      azimuthRad: EAST,
      maxDistanceMetres: 3000,
      stepMetres: 0.3,
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    // 0.3 does not divide 3000 in binary floating point; an accumulator drops one.
    expect(r.value.sampleCount).toBe(10000);
  });

  it("does not see terrain closer than one step (documented near-field limit)", () => {
    // 100 m wall from 5 m to 20 m east of the observer, nothing beyond.
    const grid = eastwardGrid((e) => (e >= 5 && e <= 20 ? 100 : 0));
    const r = marchTerrainHorizon(grid, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 1.5,
      azimuthRad: EAST,
      maxDistanceMetres: 500,
      stepMetres: 30,
      applyCurvature: false,
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    // Nothing is reported: the first sample is already past the wall, and the
    // DEM posting (~190 m here) cannot carry a 15 m feature anyway. Stated limit
    // of stepMetres, not a silent bug — near obstacles are the obstacle path's job.
    expect(r.value.horizonAltitudeRad).toBeLessThan(0);
    expect(r.value.stepMetres).toBe(30);
  });

  it("rejects a non-positive step", () => {
    const grid = eastwardGrid(() => 0);
    const r = marchTerrainHorizon(grid, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: 0,
      azimuthRad: EAST,
      stepMetres: 0,
    });
    expect(r.ok).toBe(false);
    if (r.ok) return;
    expect(r.failure.kind).toBe("malformed-input");
  });
});
