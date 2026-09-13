import { describe, expect, it } from "vitest";
import { enuToLonLat, lonLatToEnu } from "./enu.js";
import type { LonLatDeg } from "./types.js";

const BERLIN: LonLatDeg = { lon: 13.405, lat: 52.52 };

/** Spread of latitudes, both hemispheres, including one near-polar origin. */
const ORIGINS: ReadonlyArray<{ name: string; origin: LonLatDeg }> = [
  { name: "Berlin 52.5N", origin: BERLIN },
  { name: "equator", origin: { lon: 0, lat: 0 } },
  { name: "Santiago 33.5S", origin: { lon: -70.65, lat: -33.45 } },
  { name: "Svalbard 78.2N", origin: { lon: 15.65, lat: 78.22 } },
];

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

  it("matches the WGS84 parallel arc length for a 0.01 deg step east", () => {
    // Prime-vertical radius N at 52.52 deg; east arc = N cos(lat) dLon.
    const a = 6378137;
    const e2 = (1 / 298.257223563) * (2 - 1 / 298.257223563);
    const lat = (BERLIN.lat * Math.PI) / 180;
    const s = Math.sin(lat);
    const n = a / Math.sqrt(1 - e2 * s * s);
    const expected = n * Math.cos(lat) * ((0.01 * Math.PI) / 180);
    const east = lonLatToEnu(BERLIN, { lon: BERLIN.lon + 0.01, lat: BERLIN.lat });
    expect(east.e).toBeCloseTo(expected, 2); // within 1 cm over 0.7 km
  });
});

describe("enu round-trip", () => {
  /** Worst error over 16 compass directions at radius `d`. */
  const worstAt = (origin: LonLatDeg, d: number): number => {
    let worst = 0;
    for (let k = 0; k < 16; k++) {
      const angle = (k * Math.PI) / 8;
      const enu = { e: d * Math.cos(angle), n: d * Math.sin(angle) };
      const back = lonLatToEnu(origin, enuToLonLat(origin, enu));
      worst = Math.max(worst, Math.hypot(back.e - enu.e, back.n - enu.n));
    }
    return worst;
  };

  // Bounds carry ~50% headroom over the measured worst case across ALL four
  // origins: 1.28e-8 m @100 m (Svalbard), 1.246e-5 m @1 km and 1.246e-2 m @10 km
  // (both equator). Error grows as ~ d^3 / (2 R^2) from dropping the
  // tangent-plane up-component, which the per-decade ratios below also check.
  const cases: ReadonlyArray<{ d: number; bound: number }> = [
    { d: 100, bound: 2e-8 },
    { d: 1000, bound: 2e-5 },
    { d: 10000, bound: 2e-2 },
  ];

  for (const { name, origin } of ORIGINS) {
    for (const { d, bound } of cases) {
      it(`stays within ${bound} m at ${d} m from ${name}`, () => {
        expect(worstAt(origin, d)).toBeLessThan(bound);
      });
    }
  }

  it("grows as the cube of distance", () => {
    // d^3 scaling => a 10x distance is ~1000x the error.
    const e1 = worstAt(BERLIN, 1000);
    const e10 = worstAt(BERLIN, 10000);
    expect(e10 / e1).toBeGreaterThan(900);
    expect(e10 / e1).toBeLessThan(1100);
  });
});
