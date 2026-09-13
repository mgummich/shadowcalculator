import { describe, expect, it } from "vitest";
import { bboxAround, solarDayWindow } from "./geo.js";

const HOUR_MS = 3_600_000;
const DAY_MS = 24 * HOUR_MS;

describe("solarDayWindow", () => {
  it("lon 0: window symmetric about 12:00 UTC of that day", () => {
    const t = Date.UTC(2024, 5, 15, 9, 0, 0); // 09:00 UTC
    const w = solarDayWindow(0, t);
    const expectedNoon = Date.UTC(2024, 5, 15, 12, 0, 0);
    expect(w.start).toBe(expectedNoon - DAY_MS / 2);
    expect(w.end).toBe(expectedNoon + DAY_MS / 2);
  });

  it("window length is exactly 24h for any longitude", () => {
    for (const lon of [0, 15, -73.5, 179.9, -180, 180]) {
      const w = solarDayWindow(lon, Date.UTC(2024, 5, 15, 3, 0, 0));
      expect(w.end - w.start).toBe(DAY_MS);
    }
  });

  it("lon 180 and lon -180 give a window offset by +-12h from lon 0's noon", () => {
    const t = Date.UTC(2024, 5, 15, 12, 0, 0);
    const w0 = solarDayWindow(0, t);
    const w180 = solarDayWindow(180, t);
    const wNeg180 = solarDayWindow(-180, t);
    // offset = lon/15 h = +-12 h, so the solar-noon instant shifts by 12h either way.
    const noon0 = (w0.start + w0.end) / 2;
    const noon180 = (w180.start + w180.end) / 2;
    const noonNeg180 = (wNeg180.start + wNeg180.end) / 2;
    expect(Math.abs(noon180 - noon0)).toBe(12 * HOUR_MS);
    expect(Math.abs(noonNeg180 - noon0)).toBe(12 * HOUR_MS);
  });

  it("timestamp only selects which solar day, always inside [start, end]", () => {
    for (const lon of [-120, 0, 37, 151]) {
      const t = Date.UTC(2024, 5, 15, 6, 30, 0);
      const w = solarDayWindow(lon, t);
      expect(t).toBeGreaterThanOrEqual(w.start);
      expect(t).toBeLessThanOrEqual(w.end);
    }
  });
});

describe("bboxAround", () => {
  const TOLERANCE_DEG = 1e-4;

  it("500 m radius at the equator", () => {
    // 1 deg latitude ~= 111.195 km at R=6371008.8m (2*pi*R/360). 500m -> ~0.004497 deg.
    const b = bboxAround(0, 0, 500);
    const expectedSpan = 0.0044966;
    expect(b.north - 0).toBeCloseTo(expectedSpan, 3);
    expect(0 - b.south).toBeCloseTo(expectedSpan, 3);
    // At the equator, cos(lat) = 1, so the longitude span equals the latitude span.
    expect(b.east - 0).toBeCloseTo(expectedSpan, 3);
    expect(0 - b.west).toBeCloseTo(expectedSpan, 3);
    expect(Math.abs((b.east - b.west) - (b.north - b.south))).toBeLessThan(TOLERANCE_DEG);
  });

  it("500 m radius at 60 deg N: longitude span is ~2x the latitude span", () => {
    const b = bboxAround(0, 60, 500);
    const latSpan = b.north - 60;
    const lonSpan = b.east - 0;
    // cos(60deg) = 0.5, so lonSpan = latSpan / 0.5 = 2 * latSpan.
    expect(lonSpan / latSpan).toBeCloseTo(2, 2);
    expect(latSpan).toBeCloseTo(0.0044966, 3);
  });

  it("near the pole, north/south stay inside WGS84 range instead of exceeding 90", () => {
    const b = bboxAround(0, 89.999, 5000);
    expect(b.north).toBeLessThanOrEqual(90);
    expect(b.north).toBe(90);
    expect(b.south).toBeGreaterThanOrEqual(-90);
  });
});
