/**
 * REF-07 — southern hemisphere (Sydney-like, -33.87 lat): the midday sun is to
 * the NORTH, opposite of every northern-hemisphere case in this suite.
 *
 * Uses a real timestamp (not explicit SunAngles) so this is a genuine check of
 * `getSunPosition`'s azimuth convention at negative latitude, not a hand-picked
 * angle. Date: 2024-09-22, the September equinox — declination ~0 deg makes
 * the local-noon azimuth exactly north for any observer south of the equator,
 * and the resulting sun altitude (~56 deg here) stays well clear of the
 * near-zenith ill-conditioning noted in validation/pvlib/reference.test.ts.
 *
 * The UTC solar-noon estimate below (mean solar time from longitude only,
 * ignoring the equation of time) is accurate to within a few minutes; at ~56
 * deg altitude that is at most a few degrees of azimuth drift, well inside the
 * declared tolerance.
 */
import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { enuToLonLat } from "@opensun/geometry";
import { pointSunVisibility } from "@opensun/shadow-cpu";
import { squareBuilding } from "./helpers.js";

const ORIGIN = { lon: 151.2093, lat: -33.8688 }; // Sydney-like

/**
 * Max azimuth deviation from due north (0/360 deg), degrees, at local solar
 * noon on the equinox. WHY: the noon estimate below only accounts for
 * longitude, not the equation of time (up to ~+-16 min/year, ~+-7 min around
 * this date) or the observer's exact position within the fixture buildings;
 * 15 deg comfortably covers both without hiding a real azimuth-convention bug
 * (which would put the sun near south, i.e. ~180 deg off).
 */
const TOL_AZIMUTH_DEG = 15;

// Local solar noon (UTC) ~= 12:00 - longitude/15 hours (mean solar time only).
const solarNoonUtcMs = Date.UTC(2024, 8, 22, 0, 0, 0) + (12 - ORIGIN.lon / 15) * 3_600_000;

describe("REF-07 southern hemisphere", () => {
  it("midday sun is to the north (azimuth within the declared band of 0/360 deg)", () => {
    const scene: Scene = { origin: ORIGIN, buildings: [], vegetation: [] };
    const observer = { lon: ORIGIN.lon, lat: ORIGIN.lat, heightAboveGround: 0 };
    const result = pointSunVisibility(scene, observer, Math.round(solarNoonUtcMs));
    if (!result.ok) throw new Error(result.failure.detail);
    const azimuthDeg = (result.value.sun.azimuthRad * 180) / Math.PI;
    const deviationFromNorth = Math.min(azimuthDeg, 360 - azimuthDeg);
    expect(result.value.sun.altitudeRad).toBeGreaterThan(0); // sanity: it is actually midday
    expect(deviationFromNorth).toBeLessThan(TOL_AZIMUTH_DEG);
  });

  it("a building to the NORTH of a point shades it at local noon", () => {
    const building = squareBuilding(ORIGIN, "north-of-point", 0, 15, 5, 20); // centre 15 m north
    const scene: Scene = { origin: ORIGIN, buildings: [building], vegetation: [] };
    const point = enuToLonLat(ORIGIN, { e: 0, n: 0 });
    const observer = { lon: point.lon, lat: point.lat, heightAboveGround: 0 };
    const result = pointSunVisibility(scene, observer, Math.round(solarNoonUtcMs));
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sunny).toBe(false);
    expect(result.value.occlusion.kind).toBe("building");
  });

  it("the SAME building to the SOUTH of the point does not shade it", () => {
    const building = squareBuilding(ORIGIN, "south-of-point", 0, -15, 5, 20); // centre 15 m south
    const scene: Scene = { origin: ORIGIN, buildings: [building], vegetation: [] };
    const point = enuToLonLat(ORIGIN, { e: 0, n: 0 });
    const observer = { lon: point.lon, lat: point.lat, heightAboveGround: 0 };
    const result = pointSunVisibility(scene, observer, Math.round(solarNoonUtcMs));
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sunny).toBe(true);
    expect(result.value.occlusion.kind).toBe("clear");
  });
});
