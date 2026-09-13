/**
 * REF-01 — flat building, exact projected-shadow length.
 *
 * A square building on level ground with no terrain casts a shadow whose
 * horizontal reach from the wall is roofHeight / tan(altitude) — pure
 * trigonometry, independent of the polygon-clipping machinery in
 * `@opensun/geometry`. This is the cheapest possible regression net for
 * `projectPrismShadow`: if the offset math regresses, this fails exactly.
 */
import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { projectedShadows } from "@opensun/shadow-cpu";
import { squareBuilding } from "./helpers.js";

const ORIGIN = { lon: 11.5, lat: 48.1 };
const HALF_SIZE = 5; // 10 m square footprint
const ROOF_HEIGHT = 10;
const NORTH_WALL_N = HALF_SIZE; // footprint centered at the origin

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

describe("REF-01 flat building — exact shadow reach", () => {
  /**
   * Floating-point tolerance only: the expected value is the exact analytic
   * tan() identity, computed with the same Math.tan the engine effectively
   * uses (via sin/cos in projectPrismShadow), so error is limited to a few
   * ULPs through the ENU round-trip (lonLatToEnu / enuToLonLat), not physics.
   */
  const TOL_M = 1e-6;

  it("altitude 45 deg, sun due south -> shadow reaches exactly 10.0 m north of the wall", () => {
    const sun = { altitudeRad: Math.PI / 4, azimuthRad: Math.PI }; // 45 deg, azimuth 180 = south
    const result = projectedShadows(scene, sun);
    const reach = maxShadowN(result) - NORTH_WALL_N;
    // tan(45 deg) = 1, so roofHeight / tan(altitude) = 10.0 m exactly.
    expect(reach).toBeCloseTo(10.0, 6);
    expect(Math.abs(reach - 10.0)).toBeLessThan(TOL_M);
  });

  it("altitude 30 deg, sun due south -> shadow reaches 10/tan(30 deg) = 17.32050808... m", () => {
    const sun = { altitudeRad: Math.PI / 6, azimuthRad: Math.PI }; // 30 deg, azimuth 180 = south
    const result = projectedShadows(scene, sun);
    const reach = maxShadowN(result) - NORTH_WALL_N;
    const expected = ROOF_HEIGHT / Math.tan(Math.PI / 6); // 17.320508075688775
    expect(Math.abs(reach - expected)).toBeLessThan(TOL_M);
  });
});
