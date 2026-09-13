/**
 * Independent validation of @opensun/solar against pvlib-python's SPA.
 *
 * Reference data: validation/pvlib/reference.json, produced by
 * validation/pvlib/generate_reference.py with pvlib (BSD-3-Clause). See
 * docs/SCIENTIFIC_VALIDATION.md for provenance and the declared tolerances.
 *
 * Tolerances are declared here as constants and MUST NOT be relaxed to make a
 * failing implementation pass (AGENTS.md, "Define tolerances before tuning").
 */
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { apparentAltitude, getSunPosition } from "../../packages/solar/src/index.js";

/** Max absolute error in geometric elevation, degrees. */
const TOL_ELEVATION_DEG = 0.0005;
/** Max absolute error in azimuth, degrees, for cases with elevation <= 85°. */
const TOL_AZIMUTH_DEG = 0.0005;
/** Max great-circle separation on the sky sphere, degrees (all cases). */
const TOL_SEPARATION_DEG = 0.0005;
/** Max absolute error in refraction-corrected apparent elevation, degrees. */
const TOL_APPARENT_DEG = 0.0005;
/** Azimuth is ill-conditioned near the zenith; excluded from the raw azimuth bound. */
const ZENITH_GUARD_DEG = 85;

interface Case {
  name: string; class: string; site: string; utc: string;
  latitude_deg: number; longitude_deg: number; timestamp_ms: number;
  azimuth_deg: number; elevation_deg: number; apparent_elevation_deg: number;
}

const reference = JSON.parse(
  readFileSync(fileURLToPath(new URL("./reference.json", import.meta.url)), "utf8"),
) as { case_count: number; reference_implementation: string; cases: Case[] };

const DEG = Math.PI / 180;
const RAD = 180 / Math.PI;

function angleDiffDeg(a: number, b: number): number {
  let d = (a - b) % 360;
  if (d > 180) d -= 360;
  if (d < -180) d += 360;
  return Math.abs(d);
}

/** Great-circle separation between two (az, el) directions, degrees. */
function separationDeg(az1: number, el1: number, az2: number, el2: number): number {
  const c = Math.sin(el1 * DEG) * Math.sin(el2 * DEG)
    + Math.cos(el1 * DEG) * Math.cos(el2 * DEG) * Math.cos((az1 - az2) * DEG);
  return Math.acos(Math.min(1, Math.max(-1, c))) * RAD;
}

interface Stats { elevation: number; azimuth: number; separation: number; apparent: number; n: number }

const byClass = new Map<string, Stats>();
const overall: Stats = { elevation: 0, azimuth: 0, separation: 0, apparent: 0, n: 0 };

for (const c of reference.cases) {
  const p = getSunPosition({
    latitude: c.latitude_deg, longitude: c.longitude_deg, timestamp: c.timestamp_ms,
  });
  const el = p.altitude * RAD;
  const az = p.azimuth * RAD;
  const dEl = Math.abs(el - c.elevation_deg);
  const dAz = c.elevation_deg > ZENITH_GUARD_DEG ? 0 : angleDiffDeg(az, c.azimuth_deg);
  const dSep = separationDeg(az, el, c.azimuth_deg, c.elevation_deg);
  const dApp = Math.abs(apparentAltitude(p.altitude) * RAD - c.apparent_elevation_deg);

  let s = byClass.get(c.class);
  if (!s) { s = { elevation: 0, azimuth: 0, separation: 0, apparent: 0, n: 0 }; byClass.set(c.class, s); }
  for (const t of [s, overall]) {
    t.elevation = Math.max(t.elevation, dEl);
    t.azimuth = Math.max(t.azimuth, dAz);
    t.separation = Math.max(t.separation, dSep);
    t.apparent = Math.max(t.apparent, dApp);
    t.n++;
  }
}

describe(`pvlib SPA reference (${reference.case_count} cases)`, () => {
  it("covers every required case class", () => {
    for (const k of ["equator", "high-latitude", "southern-hemisphere", "mid-latitude",
      "polar-day", "polar-night", "sweep-2000-2050"]) {
      expect(byClass.get(k)?.n ?? 0).toBeGreaterThan(0);
    }
    // sunrise / solar noon / sunset events must be present
    for (const ev of ["sunrise", "solar-noon", "sunset"]) {
      expect(reference.cases.some((c) => c.name.endsWith(`/${ev}`))).toBe(true);
    }
    // leap-year date and all four seasons
    for (const s of ["leap-day", "spring-equinox", "summer-solstice", "autumn-equinox", "winter-solstice"]) {
      expect(reference.cases.some((c) => c.name.includes(`/${s}/`))).toBe(true);
    }
  });

  for (const [klass, s] of [...byClass].sort()) {
    it(`${klass} (n=${s.n}): max |Δel|=${s.elevation.toExponential(2)}° `
      + `|Δaz|=${s.azimuth.toExponential(2)}° sep=${s.separation.toExponential(2)}°`, () => {
      expect(s.elevation).toBeLessThan(TOL_ELEVATION_DEG);
      expect(s.azimuth).toBeLessThan(TOL_AZIMUTH_DEG);
      expect(s.separation).toBeLessThan(TOL_SEPARATION_DEG);
      expect(s.apparent).toBeLessThan(TOL_APPARENT_DEG);
    });
  }

  it("reports the overall error envelope", () => {
    // eslint-disable-next-line no-console
    console.log(`overall n=${overall.n} max |Δelevation|=${overall.elevation.toExponential(3)}° `
      + `max |Δazimuth|=${overall.azimuth.toExponential(3)}° `
      + `max separation=${overall.separation.toExponential(3)}° `
      + `max |Δapparent|=${overall.apparent.toExponential(3)}°`);
    expect(overall.elevation).toBeLessThan(TOL_ELEVATION_DEG);
    expect(overall.azimuth).toBeLessThan(TOL_AZIMUTH_DEG);
    expect(overall.separation).toBeLessThan(TOL_SEPARATION_DEG);
    expect(overall.apparent).toBeLessThan(TOL_APPARENT_DEG);
  });
});
