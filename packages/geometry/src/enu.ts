import type { LonLatDeg, Vec2 } from "./types.js";

/**
 * Local East-North-Up projection anchored at a scene origin.
 *
 * Implementation is a true tangent-plane projection via WGS84 ECEF: both points
 * are converted to Earth-Centred Earth-Fixed coordinates on the ellipsoid
 * (h = 0), differenced, and rotated into the ENU basis at the origin. This is
 * exact for the tangent plane — there is no small-angle or spherical-Earth
 * approximation and no cos(lat) fudge.
 *
 * The only modelling choice is that the vertical component is dropped on the way
 * out and assumed zero on the way back, i.e. the plane is tangent at the origin
 * and curvature pulls the ellipsoid below it as d^2 / (2R). The resulting
 * horizontal round-trip error grows as ~d^3 / (2R^2). Measured (see enu.test.ts):
 *
 * Measured worst-case round-trip error over 16 compass directions at each of the
 * four origins the test exercises (Berlin 52.5N, equator, Santiago 33.5S,
 * Svalbard 78.2N) — see the round-trip suite in enu.test.ts:
 *
 *   distance   worst error   worst origin
 *   100 m      1.28e-8 m     Svalbard
 *   1 km       1.25e-5 m     equator
 *   10 km      1.25e-2 m     equator
 *
 * i.e. sub-millimetre out to ~4 km and ~1 cm at 10 km, matching d^3 / (2R^2).
 *
 * Heights are not modelled here: a point's ellipsoidal height does not affect
 * its (e, n). Terrain elevation is the caller's concern.
 */

const A = 6378137; // WGS84 semi-major axis, metres
const F = 1 / 298.257223563; // WGS84 flattening
const B = A * (1 - F); // semi-minor axis
const E2 = F * (2 - F); // first eccentricity squared
const EP2 = (A * A - B * B) / (B * B); // second eccentricity squared
const DEG = Math.PI / 180;

type Ecef = { x: number; y: number; z: number };

function geodeticToEcef(latRad: number, lonRad: number): Ecef {
  const sinLat = Math.sin(latRad);
  const cosLat = Math.cos(latRad);
  const n = A / Math.sqrt(1 - E2 * sinLat * sinLat);
  const r = n * cosLat;
  return {
    x: r * Math.cos(lonRad),
    y: r * Math.sin(lonRad),
    z: n * (1 - E2) * sinLat,
  };
}

/** Bowring's closed-form ECEF -> geodetic. Sub-millimetre for near-surface points. */
function ecefToGeodetic(p: Ecef): { latRad: number; lonRad: number } {
  const pr = Math.sqrt(p.x * p.x + p.y * p.y);
  const theta = Math.atan2(p.z * A, pr * B);
  const sinT = Math.sin(theta);
  const cosT = Math.cos(theta);
  const latRad = Math.atan2(
    p.z + EP2 * B * sinT * sinT * sinT,
    pr - E2 * A * cosT * cosT * cosT,
  );
  return { latRad, lonRad: Math.atan2(p.y, p.x) };
}

type OriginBasis = {
  ecef: Ecef;
  sinLat: number;
  cosLat: number;
  sinLon: number;
  cosLon: number;
};

function basis(origin: LonLatDeg): OriginBasis {
  const latRad = origin.lat * DEG;
  const lonRad = origin.lon * DEG;
  return {
    ecef: geodeticToEcef(latRad, lonRad),
    sinLat: Math.sin(latRad),
    cosLat: Math.cos(latRad),
    sinLon: Math.sin(lonRad),
    cosLon: Math.cos(lonRad),
  };
}

/** WGS84 lon/lat (degrees) -> local ENU horizontal offset (metres) from `origin`. */
export function lonLatToEnu(origin: LonLatDeg, lonLat: LonLatDeg): Vec2 {
  const o = basis(origin);
  const p = geodeticToEcef(lonLat.lat * DEG, lonLat.lon * DEG);
  const dx = p.x - o.ecef.x;
  const dy = p.y - o.ecef.y;
  const dz = p.z - o.ecef.z;
  return {
    e: -o.sinLon * dx + o.cosLon * dy,
    n: -o.sinLat * o.cosLon * dx - o.sinLat * o.sinLon * dy + o.cosLat * dz,
  };
}

/** Local ENU horizontal offset (metres) from `origin` -> WGS84 lon/lat (degrees). */
export function enuToLonLat(origin: LonLatDeg, enu: Vec2): LonLatDeg {
  const o = basis(origin);
  const x = o.ecef.x + -o.sinLon * enu.e - o.sinLat * o.cosLon * enu.n;
  const y = o.ecef.y + o.cosLon * enu.e - o.sinLat * o.sinLon * enu.n;
  const z = o.ecef.z + o.cosLat * enu.n;
  const g = ecefToGeodetic({ x, y, z });
  return { lon: g.lonRad / DEG, lat: g.latRad / DEG };
}
