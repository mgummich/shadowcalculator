import { describe, expect, it } from "vitest";
import { apparentAltitude, deltaT, getSunPosition } from "./index.js";

const RAD = 180 / Math.PI;
const DEG = Math.PI / 180;

describe("getSunPosition — conventions and vector consistency", () => {
  const samples = [
    { latitude: 0, longitude: 0, timestamp: Date.UTC(2024, 2, 20, 12, 0, 0) },
    { latitude: 69.6492, longitude: 18.9553, timestamp: Date.UTC(2024, 5, 21, 0, 0, 0) },
    { latitude: -33.8688, longitude: 151.2093, timestamp: Date.UTC(2024, 11, 21, 2, 0, 0) },
    { latitude: 47.999, longitude: 7.8421, timestamp: Date.UTC(2024, 1, 29, 11, 30, 0) },
    { latitude: -54.8019, longitude: -68.303, timestamp: Date.UTC(2030, 8, 22, 16, 0, 0) },
    { latitude: 89.5, longitude: -170, timestamp: Date.UTC(2050, 6, 4, 6, 0, 0) },
  ];

  it("azimuth is in [0, 2π) and altitude in [-π/2, π/2]", () => {
    for (const s of samples) {
      const p = getSunPosition(s);
      expect(p.azimuth).toBeGreaterThanOrEqual(0);
      expect(p.azimuth).toBeLessThan(2 * Math.PI);
      expect(Math.abs(p.altitude)).toBeLessThanOrEqual(Math.PI / 2);
    }
  });

  it("directionENU and directionECEF are unit vectors", () => {
    for (const s of samples) {
      const { directionENU: v, directionECEF: w } = getSunPosition(s);
      expect(Math.hypot(v.e, v.n, v.u)).toBeCloseTo(1, 12);
      expect(Math.hypot(w.x, w.y, w.z)).toBeCloseTo(1, 12);
    }
  });

  it("directionENU matches azimuth (0 = North, clockwise) and altitude", () => {
    for (const s of samples) {
      const { azimuth, altitude, directionENU: v } = getSunPosition(s);
      expect(v.u).toBeCloseTo(Math.sin(altitude), 12);
      expect(Math.hypot(v.e, v.n)).toBeCloseTo(Math.cos(altitude), 12);
      // atan2(east, north) is the clockwise-from-north azimuth
      const az = (Math.atan2(v.e, v.n) + 2 * Math.PI) % (2 * Math.PI);
      expect(az).toBeCloseTo(azimuth, 10);
    }
  });

  it("directionECEF is directionENU rotated by the observer's latitude/longitude", () => {
    for (const s of samples) {
      const { directionENU: v, directionECEF: w } = getSunPosition(s);
      const sinLat = Math.sin(s.latitude * DEG), cosLat = Math.cos(s.latitude * DEG);
      const sinLon = Math.sin(s.longitude * DEG), cosLon = Math.cos(s.longitude * DEG);
      // inverse rotation ECEF -> ENU
      expect(-sinLon * w.x + cosLon * w.y).toBeCloseTo(v.e, 12);
      expect(-sinLat * cosLon * w.x - sinLat * sinLon * w.y + cosLat * w.z).toBeCloseTo(v.n, 12);
      expect(cosLat * cosLon * w.x + cosLat * sinLon * w.y + sinLat * w.z).toBeCloseTo(v.u, 12);
    }
  });

  it("sun is due south at local solar noon in the northern hemisphere", () => {
    // Greenwich meridian, equinox: solar noon is close to 12:00 UTC (equation of time ~ -7 min).
    const p = getSunPosition({ latitude: 51.4779, longitude: 0, timestamp: Date.UTC(2024, 2, 20, 12, 7, 30) });
    expect(Math.abs(p.azimuth * RAD - 180)).toBeLessThan(0.5);
  });

  it("polar day keeps the sun above the horizon for a full day at Tromsø", () => {
    for (let h = 0; h < 24; h++) {
      const p = getSunPosition({ latitude: 69.6492, longitude: 18.9553, timestamp: Date.UTC(2024, 5, 21, h) });
      expect(p.altitude).toBeGreaterThan(0);
    }
  });

  it("polar night keeps the sun below the horizon for a full day at Tromsø", () => {
    for (let h = 0; h < 24; h++) {
      const p = getSunPosition({ latitude: 69.6492, longitude: 18.9553, timestamp: Date.UTC(2024, 11, 15, h) });
      expect(p.altitude).toBeLessThan(0);
    }
  });

  it("rejects out-of-range inputs instead of returning nonsense", () => {
    expect(() => getSunPosition({ latitude: 91, longitude: 0, timestamp: 0 })).toThrow(RangeError);
    expect(() => getSunPosition({ latitude: NaN, longitude: 0, timestamp: 0 })).toThrow(RangeError);
    expect(() => getSunPosition({ latitude: 0, longitude: 0, timestamp: NaN })).toThrow(RangeError);
  });
});

describe("apparentAltitude", () => {
  it("raises the sun and never lowers it while it is visible", () => {
    for (const geoDeg of [0, 1, 5, 20, 45, 89]) {
      const app = apparentAltitude(geoDeg * DEG) * RAD;
      expect(app).toBeGreaterThan(geoDeg);
      expect(app - geoDeg).toBeLessThan(0.6); // refraction never exceeds ~0.57° at the horizon
    }
  });

  it("is a no-op once the sun is well below the horizon", () => {
    expect(apparentAltitude(-5 * DEG)).toBe(-5 * DEG);
  });

  it("is not applied to the geometric altitude returned by getSunPosition", () => {
    const p = getSunPosition({ latitude: 47.999, longitude: 7.8421, timestamp: Date.UTC(2024, 2, 20, 5, 45) });
    expect(apparentAltitude(p.altitude)).not.toBe(p.altitude);
  });
});

describe("NREL SPA published example (Reda & Andreas, NREL/TP-560-34302, Appendix A.5)", () => {
  // 2003-10-17 12:30:30 local (UTC-7) at 39.742476 N, 105.1786 W.
  // Published result: topocentric azimuth 194.34024°, apparent (refracted) zenith 50.11162°
  // at 820 mbar / 11 °C. Two known offsets from the published setup:
  //   - the paper's observer is at 1830.14 m; this API assumes 0 m (parallax ~1e-4°)
  //   - the paper fixes ΔT = 67 s; this implementation derives ΔT ≈ 64.5 s from the
  //     Espenak & Meeus polynomial (~2.5 s ≈ 6e-4° of rotation)
  // Tolerance is therefore 0.001°, declared before measuring. This is an ABSOLUTE
  // anchor independent of pvlib.
  const TOL_DEG = 0.001;
  const p = getSunPosition({
    latitude: 39.742476, longitude: -105.1786, timestamp: Date.UTC(2003, 9, 17, 19, 30, 30),
  });

  it("reproduces the published topocentric azimuth", () => {
    expect(Math.abs(p.azimuth * RAD - 194.34024)).toBeLessThan(TOL_DEG);
  });

  it("reproduces the published apparent zenith angle", () => {
    const apparent = apparentAltitude(p.altitude, { pressureHPa: 820, temperatureC: 11 }) * RAD;
    expect(Math.abs(90 - apparent - 50.11162)).toBeLessThan(TOL_DEG);
  });
});

describe("deltaT", () => {
  it("matches published ΔT values to a few seconds", () => {
    expect(deltaT(2003, 10)).toBeGreaterThan(60);
    expect(deltaT(2003, 10)).toBeLessThan(70);
    expect(deltaT(2024, 1)).toBeGreaterThan(65);
    expect(deltaT(2024, 1)).toBeLessThan(80);
  });
});
