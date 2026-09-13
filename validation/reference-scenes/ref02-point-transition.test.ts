/**
 * REF-02 — point/building transition across a shadow edge.
 *
 * Same tan() geometry as REF-01, but exercised through `pointSunVisibility`
 * instead of `projectedShadows`: this is the regression net for
 * `visibilityAt`'s building branch (rayVsPrism + occlusion classification),
 * a different code path from the shadow projector.
 *
 * Building "B" is a 10 x 10 m, 10 m tall square centered 12 m SOUTH of the
 * observation point (its near/north wall at n=-7, i.e. 7 m south of the
 * point) — between the point and a due-south sun, so it can occlude it. The
 * ray towards the sun rises at (distance south) * tan(altitude):
 *   - altitude 45 deg -> height at the near wall (7 m away) = 7 * tan(45) =
 *     7 m, inside the building's 0..10 m height range -> shaded.
 *   - altitude atan(2) (~63.43 deg) -> height at the near wall = 7 * tan(atan 2)
 *     = 14 m, already above the 10 m roof, and height only increases with
 *     distance -> the ray clears the roof for the building's entire depth
 *     (near wall to far wall, n=-7..-17) -> sunny. 4 m of headroom (14 vs 10 m)
 *     at the near wall, comfortably clear of ray/prism edge epsilons
 *     (EPS_LENGTH in @opensun/geometry).
 */
import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { pointSunVisibility } from "@opensun/shadow-cpu";
import { squareBuilding } from "./helpers.js";

const ORIGIN = { lon: 11.5, lat: 48.1 };
const HALF_SIZE = 5; // 10 m square footprint
const ROOF_HEIGHT = 10;
const BUILDING_CENTER_N = -12;
const OBSERVER = { lon: ORIGIN.lon, lat: ORIGIN.lat, heightAboveGround: 0 };

const scene: Scene = {
  origin: ORIGIN,
  buildings: [squareBuilding(ORIGIN, "B", 0, BUILDING_CENTER_N, HALF_SIZE, ROOF_HEIGHT)],
  vegetation: [],
};

describe("REF-02 point/building transition", () => {
  it("altitude 45 deg due south: point is shaded by building B", () => {
    const sun = { altitudeRad: Math.PI / 4, azimuthRad: Math.PI };
    const result = pointSunVisibility(scene, OBSERVER, sun);
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sunny).toBe(false);
    expect(result.value.occlusion.kind).toBe("building");
    if (result.value.occlusion.kind === "building") {
      expect(result.value.occlusion.obstacleId).toBe("B");
    }
  });

  it("altitude atan(2) (~63.43 deg) due south: point is sunny, clear", () => {
    const sun = { altitudeRad: Math.atan(2), azimuthRad: Math.PI };
    const result = pointSunVisibility(scene, OBSERVER, sun);
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sunny).toBe(true);
    expect(result.value.occlusion.kind).toBe("clear");
  });
});
