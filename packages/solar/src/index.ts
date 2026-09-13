/**
 * @opensun/solar — topocentric solar position.
 *
 * Algorithm: NREL Solar Position Algorithm (SPA), Reda & Andreas,
 * "Solar Position Algorithm for Solar Radiation Applications",
 * NREL/TP-560-34302 (rev. Jan 2008). Implemented here from the published
 * step list (3.1 … 3.14); the periodic-term tables live in `spa-tables.ts`.
 * Stated accuracy of the algorithm: ±0.0003° in solar zenith and azimuth
 * for the years -2000 to 6000. Measured accuracy of THIS implementation
 * against pvlib's independent SPA: see docs/SCIENTIFIC_VALIDATION.md.
 *
 * Conventions (see AGENTS.md — radians internally, degrees only at this edge):
 *  - `latitude`/`longitude` are WGS84 DEGREES (the only degree-valued inputs).
 *    Latitude must lie in [-90, 90]; any finite longitude is accepted and wrapped.
 *  - `timestamp` is UTC epoch milliseconds.
 *  - `azimuth` is RADIANS, 0 = geographic North, increasing clockwise
 *    (East = π/2, South = π, West = 3π/2), range [0, 2π).
 *  - `altitude` is RADIANS above the geometric horizon, GEOMETRIC — no
 *    atmospheric refraction. Use `apparentAltitude()` for the refracted value.
 *  - Observer elevation is assumed 0 m above the WGS84 ellipsoid. The effect on
 *    topocentric position is below 1e-4 ° for elevations under 3000 m.
 */

import {
  L0, L1, L2, L3, L4, L5, B0, B1, R0, R1, R2, R3, R4,
  NUTATION_YTERMS, NUTATION_ABCD,
} from "./spa-tables.js";

const DEG = Math.PI / 180;
const RAD = 180 / Math.PI;

export interface SunPositionInput {
  /** WGS84 latitude in DEGREES, positive north. */
  latitude: number;
  /** WGS84 longitude in DEGREES, positive east. */
  longitude: number;
  /** UTC epoch milliseconds. */
  timestamp: number;
}

export interface SunPosition {
  /** Radians, 0 = North, clockwise, [0, 2π). */
  azimuth: number;
  /** Radians above the horizon, geometric (no refraction). */
  altitude: number;
  /** Unit vector toward the sun in the local East-North-Up frame. */
  directionENU: { e: number; n: number; u: number };
  /** Unit vector toward the sun in earth-centred earth-fixed coordinates. */
  directionECEF: { x: number; y: number; z: number };
}

/** Sum a VSOP87 periodic term table: Σ A·cos(B + C·jme). */
function periodic(table: readonly (readonly [number, number, number])[], jme: number): number {
  let s = 0;
  for (const [a, b, c] of table) s += a * Math.cos(b + c * jme);
  return s;
}

function poly(tables: readonly (readonly (readonly [number, number, number])[])[], jme: number): number {
  let s = 0;
  for (let i = tables.length - 1; i >= 0; i--) s = s * jme + periodic(tables[i]!, jme);
  return s / 1e8;
}

function wrap360(d: number): number {
  const r = d % 360;
  return r < 0 ? r + 360 : r;
}

/**
 * ΔT = TT − UT1 in seconds, Espenak & Meeus polynomial expressions as published by
 * NASA GSFC (https://eclipse.gsfc.nasa.gov/SEcat5/deltatpoly.html). Valid here for
 * years ≥ 1900; earlier years fall back to the long-term parabola.
 *
 * The polynomial is an extrapolation past ~2015 and drifts from observed IERS values:
 * it gives 73.90 s for 2024.04 where the observed ΔT is ≈ 69.2 s. ΔT enters only the
 * ephemeris time used for the Earth's orbital position (not sidereal time), so 5 s of
 * ΔT error moves the sun by ≈ 2e-4°, well inside the 0.01° accuracy target. Measured:
 * substituting a constant 69 s changes no reference case by more than 5e-4°.
 */
export function deltaT(year: number, month: number): number {
  const y = year + (month - 0.5) / 12;
  if (year >= 2150) return -20 + 32 * ((y - 1820) / 100) ** 2;
  if (year >= 2050) return -20 + 32 * ((y - 1820) / 100) ** 2 - 0.5628 * (2150 - y);
  if (year >= 2005) { const t = y - 2000; return 62.92 + 0.32217 * t + 0.005589 * t * t; }
  if (year >= 1986) {
    const t = y - 2000;
    return 63.86 + 0.3345 * t - 0.060374 * t ** 2 + 0.0017275 * t ** 3
      + 0.000651814 * t ** 4 + 0.00002373599 * t ** 5;
  }
  if (year >= 1961) { const t = y - 1975; return 45.45 + 1.067 * t - t ** 2 / 260 - t ** 3 / 718; }
  if (year >= 1941) { const t = y - 1950; return 29.07 + 0.407 * t - t ** 2 / 233 + t ** 3 / 2547; }
  if (year >= 1920) { const t = y - 1920; return 21.20 + 0.84493 * t - 0.0761 * t ** 2 + 0.0020936 * t ** 3; }
  if (year >= 1900) {
    const t = y - 1900;
    return -2.79 + 1.494119 * t - 0.0598939 * t ** 2 + 0.0061966 * t ** 3 - 0.000197 * t ** 4;
  }
  return -20 + 32 * ((y - 1820) / 100) ** 2;
}

/** Geocentric quantities that do not depend on the observer. */
interface Geocentric {
  /** Right ascension, degrees. */ alpha: number;
  /** Declination, degrees. */ delta: number;
  /** Apparent sidereal time at Greenwich, degrees. */ nu: number;
  /** Earth-sun distance, AU. */ radius: number;
}

function geocentric(timestamp: number): Geocentric {
  const jd = timestamp / 86400000 + 2440587.5;
  const d = new Date(timestamp);
  const jde = jd + deltaT(d.getUTCFullYear(), d.getUTCMonth() + 1) / 86400;
  const jc = (jd - 2451545) / 36525;
  const jce = (jde - 2451545) / 36525;
  const jme = jce / 10;

  // 3.2 heliocentric longitude/latitude (radians → degrees) and radius vector (AU)
  const lDeg = wrap360(poly([L0, L1, L2, L3, L4, L5], jme) * RAD);
  const bDeg = poly([B0, B1], jme) * RAD;
  const radius = poly([R0, R1, R2, R3, R4], jme);

  // 3.3 geocentric longitude Θ and latitude β
  const theta = wrap360(lDeg + 180);
  const beta = -bDeg;

  // 3.4 nutation in longitude and obliquity
  const x = [
    297.85036 + 445267.111480 * jce - 0.0019142 * jce ** 2 + jce ** 3 / 189474,
    357.52772 + 35999.050340 * jce - 0.0001603 * jce ** 2 - jce ** 3 / 300000,
    134.96298 + 477198.867398 * jce + 0.0086972 * jce ** 2 + jce ** 3 / 56250,
    93.27191 + 483202.017538 * jce - 0.0036825 * jce ** 2 + jce ** 3 / 327270,
    125.04452 - 1934.136261 * jce + 0.0020708 * jce ** 2 + jce ** 3 / 450000,
  ];
  let dpsi = 0, deps = 0;
  for (let i = 0; i < NUTATION_YTERMS.length; i++) {
    const yTerm = NUTATION_YTERMS[i]!;
    const [a, b, c, dd] = NUTATION_ABCD[i]!;
    let sum = 0;
    for (let j = 0; j < 5; j++) sum += x[j]! * yTerm[j]!;
    sum *= DEG;
    dpsi += (a + b * jce) * Math.sin(sum);
    deps += (c + dd * jce) * Math.cos(sum);
  }
  dpsi /= 36000000;
  deps /= 36000000;

  // 3.5 true obliquity of the ecliptic
  const u = jme / 10;
  const eps0 = 84381.448 - 4680.93 * u - 1.55 * u ** 2 + 1999.25 * u ** 3
    - 51.38 * u ** 4 - 249.67 * u ** 5 - 39.05 * u ** 6 + 7.12 * u ** 7
    + 27.87 * u ** 8 + 5.79 * u ** 9 + 2.45 * u ** 10;
  const eps = eps0 / 3600 + deps;

  // 3.6 aberration correction, 3.7 apparent sun longitude
  const lambda = theta + dpsi - 20.4898 / (3600 * radius);

  // 3.8 apparent sidereal time at Greenwich
  const nu0 = wrap360(280.46061837 + 360.98564736629 * (jd - 2451545)
    + 0.000387933 * jc ** 2 - jc ** 3 / 38710000);
  const nu = nu0 + dpsi * Math.cos(eps * DEG);

  // 3.9 / 3.10 geocentric right ascension and declination
  const lr = lambda * DEG, er = eps * DEG, br = beta * DEG;
  const alpha = wrap360(Math.atan2(
    Math.sin(lr) * Math.cos(er) - Math.tan(br) * Math.sin(er), Math.cos(lr)) * RAD);
  const delta = Math.asin(
    Math.sin(br) * Math.cos(er) + Math.cos(br) * Math.sin(er) * Math.sin(lr)) * RAD;

  return { alpha, delta, nu, radius };
}

/** Topocentric azimuth/elevation in degrees (elevation is geometric). */
function topocentric(lat: number, lon: number, g: Geocentric): { azimuth: number; elevation: number } {
  const phi = lat * DEG;
  const h = wrap360(g.nu + lon - g.alpha) * DEG;   // 3.11 observer hour angle
  const deltaR = g.delta * DEG;

  // 3.12 topocentric sun position (equatorial horizontal parallax; observer at 0 m)
  const xi = (8.794 / (3600 * g.radius)) * DEG;
  const uu = Math.atan(0.99664719 * Math.tan(phi));
  const xTerm = Math.cos(uu);
  const yTerm = 0.99664719 * Math.sin(uu);
  const dAlpha = Math.atan2(
    -xTerm * Math.sin(xi) * Math.sin(h),
    Math.cos(deltaR) - xTerm * Math.sin(xi) * Math.cos(h));
  const deltaPrime = Math.atan2(
    (Math.sin(deltaR) - yTerm * Math.sin(xi)) * Math.cos(dAlpha),
    Math.cos(deltaR) - xTerm * Math.sin(xi) * Math.cos(h));
  const hPrime = h - dAlpha;

  // 3.14 topocentric elevation (geometric) and azimuth
  const elevation = Math.asin(Math.sin(phi) * Math.sin(deltaPrime)
    + Math.cos(phi) * Math.cos(deltaPrime) * Math.cos(hPrime));
  const gamma = Math.atan2(Math.sin(hPrime),
    Math.cos(hPrime) * Math.sin(phi) - Math.tan(deltaPrime) * Math.cos(phi));
  return { azimuth: wrap360(gamma * RAD + 180), elevation: elevation * RAD };
}

/**
 * Atmospheric refraction correction (SPA step 3.14.3 / Bennett's formula as used by NREL).
 * Takes the GEOMETRIC altitude in radians, returns the APPARENT altitude in radians.
 * Refraction is a weather-dependent estimate (~0.01° uncertainty at the horizon even with
 * exact pressure and temperature); never mix it into geometric results.
 */
export function apparentAltitude(
  altitude: number,
  options: { pressureHPa?: number; temperatureC?: number; atmosRefractDeg?: number } = {},
): number {
  const { pressureHPa = 1013.25, temperatureC = 12, atmosRefractDeg = 0.5667 } = options;
  const e0 = altitude * RAD;
  const SUN_RADIUS = 0.26667;
  if (e0 < -(SUN_RADIUS + atmosRefractDeg)) return altitude; // sun fully below the horizon
  const dE = (pressureHPa / 1010) * (283 / (273 + temperatureC))
    * 1.02 / (60 * Math.tan((e0 + 10.3 / (e0 + 5.11)) * DEG));
  return (e0 + dE) * DEG;
}

/** Topocentric sun position. See the module header for units and conventions. */
export function getSunPosition({ latitude, longitude, timestamp }: SunPositionInput): SunPosition {
  if (!Number.isFinite(latitude) || latitude < -90 || latitude > 90) {
    throw new RangeError(`latitude must be a finite value in [-90, 90] degrees, got ${latitude}`);
  }
  // Any finite longitude is accepted: the hour-angle computation wraps modulo 360°, so
  // -181°, 179° and 539° are the same meridian and give identical results. Latitude has
  // no such symmetry, so it is range-checked.
  if (!Number.isFinite(longitude)) {
    throw new RangeError(`longitude must be a finite value in degrees, got ${longitude}`);
  }
  if (!Number.isFinite(timestamp)) {
    throw new RangeError(`timestamp must be finite UTC epoch milliseconds, got ${timestamp}`);
  }

  const t = topocentric(latitude, longitude, geocentric(timestamp));
  const azimuth = t.azimuth * DEG;
  const altitude = t.elevation * DEG;

  const cosAlt = Math.cos(altitude);
  const e = cosAlt * Math.sin(azimuth);
  const n = cosAlt * Math.cos(azimuth);
  const u = Math.sin(altitude);

  const sinLat = Math.sin(latitude * DEG), cosLat = Math.cos(latitude * DEG);
  const sinLon = Math.sin(longitude * DEG), cosLon = Math.cos(longitude * DEG);
  return {
    azimuth,
    altitude,
    directionENU: { e, n, u },
    directionECEF: {
      x: -sinLon * e - sinLat * cosLon * n + cosLat * cosLon * u,
      y: cosLon * e - sinLat * sinLon * n + cosLat * sinLon * u,
      z: cosLat * n + sinLat * u,
    },
  };
}
