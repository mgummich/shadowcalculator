/**
 * REF-08 — flat building on non-zero DEM ground, exact projected-shadow length.
 *
 * Regression for the ~287 m shadow-displacement defect: `prepareScene` places
 * a building's base/roof on ABSOLUTE DEM ground (here a flat 519 m plateau,
 * matching the Munich-area elevation the defect was found at), so the shadow
 * plane must default to that same ground elevation. Before the fix the plane
 * stayed pinned at 0 and every shadow was offset by ~(519 - 0) / tan(altitude).
 *
 * Same building/geometry as REF-01 (10 m cube, 45 deg sun due south -> 10.0 m
 * reach), just with a DEM under it. If the datum is wrong, this fails by
 * ~519 m, not by a rounding error — an easy fixture to read at a glance.
 */
import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { projectedShadows } from "@opensun/shadow-cpu";
import {
  lonLatToTile,
  tileKey,
  tilePixelToLonLat,
  type DemTile,
  type ElevationGrid,
} from "@opensun/terrain";
import { squareBuilding } from "./helpers.js";

const ZOOM = 13;
const TILE_SIZE = 256;
const GROUND_ELEVATION_M = 519; // Munich-area DEM elevation the defect was found at
const HALF_SIZE = 5; // 10 m square footprint
const ROOF_HEIGHT = 10;
const NORTH_WALL_N = HALF_SIZE; // footprint centred at the origin

const home = lonLatToTile(11.5, 48.1, ZOOM);
const ORIGIN = tilePixelToLonLat(home, 128, 128, TILE_SIZE);

const heights = new Float32Array(TILE_SIZE * TILE_SIZE).fill(GROUND_ELEVATION_M);
const tile: DemTile = { width: TILE_SIZE, height: TILE_SIZE, heights };
const grid: ElevationGrid = { zoom: ZOOM, tileSize: TILE_SIZE, tiles: new Map([[tileKey(home.x, home.y), tile]]) };
const terrain = { grid };

const scene: Scene = {
  origin: ORIGIN,
  buildings: [squareBuilding(ORIGIN, "B", 0, 0, HALF_SIZE, ROOF_HEIGHT)],
  vegetation: [],
};

/** Northernmost `n` coordinate across every emitted shadow vertex. */
function maxShadowN(result: ReturnType<typeof projectedShadows>): number {
  if (!result.ok) throw new Error(result.failure.detail);
  let max = -Infinity;
  for (const s of result.value.shadows) {
    if (s.shadow.kind !== "shadow") continue;
    for (const piece of s.shadow.pieces) {
      for (const v of [piece.outer, ...piece.holes].flat()) max = Math.max(max, v.n);
    }
  }
  return max;
}

describe("REF-08 flat building on 519 m DEM ground — exact shadow reach", () => {
  /**
   * Floating-point tolerance only, same as REF-01: expected value is the
   * exact analytic tan() identity, error limited to a few ULPs through the
   * ENU round-trip and the bilinear DEM sample (constant here, so exact),
   * not physics.
   */
  const TOL_M = 1e-6;

  it("45 deg sun due south -> shadow STILL reaches exactly 10.0 m north of the wall on 519 m ground", () => {
    const sun = { altitudeRad: Math.PI / 4, azimuthRad: Math.PI };
    const result = projectedShadows(scene, sun, { terrain });
    if (!result.ok) throw new Error(result.failure.detail);
    // The plane sits at the DEM ground datum, not at 0.
    expect(result.value.planeHeight).toBeCloseTo(GROUND_ELEVATION_M, 6);
    const reach = maxShadowN(result) - NORTH_WALL_N;
    expect(Math.abs(reach - 10.0)).toBeLessThan(TOL_M);
  });
});
