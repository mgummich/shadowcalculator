/**
 * Shared construction helpers for the hand-derived reference fixtures
 * REF-01..REF-07 (see AGENTS.md "Verification"). Not a fixture framework —
 * every scene here needs an axis-aligned square footprint, so it is built
 * once. Coordinates are derived through `enuToLonLat`, the exact inverse of
 * the `lonLatToEnu` projection `@opensun/shadow-cpu` uses internally, so a
 * footprint placed "5 m east of the origin" really is 5 m east once the
 * engine reprojects it — no flat-earth degree approximation in between.
 */
import { enuToLonLat, type LonLatDeg } from "@opensun/geometry";
import type { BuildingObstacle, HeightQuality, Position } from "@opensun/data-model";

/** Axis-aligned square ring, `halfSize` m from (centerE, centerN), closed, lon/lat degrees. */
export function squareRingDeg(
  origin: LonLatDeg,
  centerE: number,
  centerN: number,
  halfSize: number,
): Position[] {
  const corners: ReadonlyArray<readonly [number, number]> = [
    [centerE - halfSize, centerN - halfSize],
    [centerE + halfSize, centerN - halfSize],
    [centerE + halfSize, centerN + halfSize],
    [centerE - halfSize, centerN + halfSize],
  ];
  const ring = corners.map(([e, n]) => {
    const p = enuToLonLat(origin, { e, n });
    return [p.lon, p.lat] as Position;
  });
  ring.push(ring[0] as Position);
  return ring;
}

/** A square-footprint building, flat roof, in the ENU frame of `origin`. */
export function squareBuilding(
  origin: LonLatDeg,
  id: string,
  centerE: number,
  centerN: number,
  halfSize: number,
  roofHeight: number,
  baseHeight = 0,
  heightQuality: HeightQuality = "explicit",
): BuildingObstacle {
  return {
    id,
    footprint: { type: "Polygon", coordinates: [squareRingDeg(origin, centerE, centerN, halfSize)] },
    baseHeight,
    roofHeight,
    heightQuality,
    source: { provider: "reference-fixture", sourceId: id },
  };
}
