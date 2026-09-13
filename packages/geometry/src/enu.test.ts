import { describe, expect, it } from "vitest";
import { enuToLonLat, lonLatToEnu } from "./enu.js";
import type { LonLatDeg } from "./types.js";

const BERLIN: LonLatDeg = { lon: 13.405, lat: 52.52 };

describe("lonLatToEnu", () => {
  it("maps the origin to (0,0)", () => {
    const p = lonLatToEnu(BERLIN, BERLIN);
    expect(p.e).toBeCloseTo(0, 9);
    expect(p.n).toBeCloseTo(0, 9);
  });

  it("puts east of origin on +e and north of origin on +n", () => {
    const east = lonLatToEnu(BERLIN, { lon: BERLIN.lon + 0.01, lat: BERLIN.lat });
    expect(east.e).toBeGreaterThan(0);
    expect(Math.abs(east.n)).toBeLessThan(0.1);
    const north = lonLatToEnu(BERLIN, { lon: BERLIN.lon, lat: BERLIN.lat + 0.01 });
    expect(north.n).toBeGreaterThan(0);
    expect(Math.abs(north.e)).toBeLessThan(1e-9);
  });

  it("matches the WGS84 meridian arc length for a 0.01 deg step north", () => {
    // Meridian radius of curvature at 52.52 deg: M = a(1-e2)/(1-e2 sin^2 lat)^1.5
    const a = 6378137;
    const e2 = (1 / 298.257223563) * (2 - 1 / 298.257223563);
    const lat = (BERLIN.lat * Math.PI) / 180;
    const s = Math.sin(lat);
    const m = (a * (1 - e2)) / Math.pow(1 - e2 * s * s, 1.5);
    const expected = m * ((0.01 * Math.PI) / 180);
    const north = lonLatToEnu(BERLIN, { lon: BERLIN.lon, lat: BERLIN.lat + 0.01 });
    expect(north.n).toBeCloseTo(expected, 2); // within 1 cm over 1.1 km
  });
});

describe("enu round-trip", () => {
  // Bounds are the measured maxima (1.3e-8 / 1.3e-5 / 1.3e-2 m over 16 compass
  // directions at this origin) with ~50% headroom. Error grows ~ d^3 / (2 R^2)
  // from dropping the tangent-plane up-component.
  const cases: ReadonlyArray<{ d: number; bound: number }> = [
    { d: 100, bound: 2e-8 },
    { d: 1000, bound: 2e-5 },
    { d: 10000, bound: 2e-2 },
  ];

  for (const { d, bound } of cases) {
    it(`stays within ${bound} m at ${d} m from origin`, () => {
      let worst = 0;
      for (let k = 0; k < 16; k++) {
        const angle = (k * Math.PI) / 8;
        const enu = { e: d * Math.cos(angle), n: d * Math.sin(angle) };
        const back = lonLatToEnu(BERLIN, enuToLonLat(BERLIN, enu));
        worst = Math.max(worst, Math.hypot(back.e - enu.e, back.n - enu.n));
      }
      expect(worst).toBeLessThan(bound);
    });
  }

  it("is deterministic", () => {
    const enu = { e: 1234.5, n: -678.9 };
    const a = enuToLonLat(BERLIN, enu);
    const b = enuToLonLat(BERLIN, enu);
    expect(a).toEqual(b);
  });
});
