import { describe, expect, it } from "vitest";
import { EPS_SIN } from "./epsilon.js";
import { pointInPolygon } from "./polygon.js";
import { pointInProjectedShadow, projectPrismShadow } from "./shadow.js";
import type { Prism, Vec3 } from "./types.js";

const SQUARE = [
  { e: 0, n: 0 },
  { e: 10, n: 0 },
  { e: 10, n: 10 },
  { e: 0, n: 10 },
];

/** 10x10 footprint, 10 m tall, standing on u = 0. */
const TOWER: Prism = {
  footprint: { outer: SQUARE, holes: [] },
  baseHeight: 0,
  roofHeight: 10,
};

/** Sun direction (towards the sun) from altitude and azimuth, both radians. */
const sunAt = (altitude: number, azimuth: number): Vec3 => ({
  e: Math.cos(altitude) * Math.sin(azimuth),
  n: Math.cos(altitude) * Math.cos(azimuth),
  u: Math.sin(altitude),
});

const EAST_45 = sunAt(Math.PI / 4, Math.PI / 2);

describe("projectPrismShadow", () => {
  it("casts a shadow exactly one building height long at 45 degrees altitude", () => {
    const shadow = projectPrismShadow(TOWER, EAST_45, 0);
    expect(shadow.kind).toBe("shadow");
    if (shadow.kind !== "shadow") return;

    // Sun in the east -> shadow extends west. Tip is 10 m (= roofHeight) past
    // the footprint's western edge at e = 0.
    expect(pointInProjectedShadow(shadow, { e: -9.9, n: 5 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: -10.1, n: 5 })).toBe(false);
    // Nothing is cast east of the footprint.
    expect(pointInProjectedShadow(shadow, { e: 10.1, n: 5 })).toBe(false);
    // The ground under the building is in its own shadow.
    expect(pointInProjectedShadow(shadow, { e: 5, n: 5 })).toBe(true);
    // Not beyond the footprint in n.
    expect(pointInProjectedShadow(shadow, { e: -5, n: 10.1 })).toBe(false);
  });

  it("places the projected roof outline exactly one height to the west", () => {
    const shadow = projectPrismShadow(TOWER, EAST_45, 0);
    if (shadow.kind !== "shadow") throw new Error("expected a shadow");
    const roof = shadow.pieces[1]!;
    for (let i = 0; i < SQUARE.length; i++) {
      expect(roof.outer[i]!.e).toBeCloseTo(SQUARE[i]!.e - 10, 12);
      expect(roof.outer[i]!.n).toBeCloseTo(SQUARE[i]!.n, 12);
    }
  });

  it("casts height/tan(altitude) at 30 degrees", () => {
    const shadow = projectPrismShadow(TOWER, sunAt(Math.PI / 6, Math.PI / 2), 0);
    if (shadow.kind !== "shadow") throw new Error("expected a shadow");
    const expected = 10 / Math.tan(Math.PI / 6); // 10*sqrt(3) ~ 17.3205
    expect(pointInProjectedShadow(shadow, { e: -expected + 1e-6, n: 5 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: -expected - 1e-3, n: 5 })).toBe(false);
  });

  it("collapses to the footprint with the sun at the zenith", () => {
    const shadow = projectPrismShadow(TOWER, { e: 0, n: 0, u: 1 }, 0);
    if (shadow.kind !== "shadow") throw new Error("expected a shadow");
    expect(pointInProjectedShadow(shadow, { e: 5, n: 5 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: 10.001, n: 5 })).toBe(false);
    expect(pointInProjectedShadow(shadow, { e: -0.001, n: 5 })).toBe(false);
  });

  it("projects onto a raised plane using only the part above it", () => {
    // Plane at u = 5 halves the effective height, so the shadow is 5 m long.
    const shadow = projectPrismShadow(TOWER, EAST_45, 5);
    if (shadow.kind !== "shadow") throw new Error("expected a shadow");
    expect(pointInProjectedShadow(shadow, { e: -4.9, n: 5 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: -5.1, n: 5 })).toBe(false);
  });

  it("offsets the whole shadow for a prism floating above the plane", () => {
    const floating: Prism = { ...TOWER, baseHeight: 10, roofHeight: 20 };
    const shadow = projectPrismShadow(floating, EAST_45, 0);
    if (shadow.kind !== "shadow") throw new Error("expected a shadow");
    // The base outline lands 10 m west, the roof outline 20 m west.
    expect(pointInProjectedShadow(shadow, { e: -5, n: 5 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: -19.9, n: 5 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: -20.1, n: 5 })).toBe(false);
    expect(pointInProjectedShadow(shadow, { e: 5, n: 5 })).toBe(false);
  });

  describe("non-convex courtyard", () => {
    // 20x20 block with a U-shaped courtyard opening north: two arms at
    // e in [4,8] and e in [12,16] for n in [8,16], joined by a base at n in [4,8].
    // The material tine between the arms is e in [8,12], n in [8,16].
    const U_COURTYARD: Prism = {
      footprint: {
        outer: [
          { e: 0, n: 0 },
          { e: 20, n: 0 },
          { e: 20, n: 20 },
          { e: 0, n: 20 },
        ],
        holes: [
          [
            { e: 4, n: 4 },
            { e: 16, n: 4 },
            { e: 16, n: 16 },
            { e: 12, n: 16 },
            { e: 12, n: 8 },
            { e: 8, n: 8 },
            { e: 8, n: 16 },
            { e: 4, n: 16 },
          ],
        ],
      },
      baseHeight: 0,
      roofHeight: 7,
    };

    it("shades the point only the swept hole walls can reach", () => {
      // Sun in the east at 45 deg -> every height h projects h metres west, so
      // the roof outline lands 7 m west of the base outline.
      const shadow = projectPrismShadow(U_COURTYARD, EAST_45, 0);
      if (shadow.kind !== "shadow") throw new Error("expected a shadow");

      // (6,12) sits in the WEST arm of the courtyard, so the projected base
      // outline does not cover it; 7 m east at (13,12) sits in the EAST arm, so
      // the projected roof outline does not cover it either. In between, at
      // (9,12), the sightline crosses the material tine — so the point IS shaded,
      // and only a quad swept from a HOLE edge can report it.
      expect(pointInProjectedShadow(shadow, { e: 6, n: 12 })).toBe(true);

      // Sanity: the two outline pieces really do exclude it, and the tine really
      // is material.
      expect(pointInPolygon(shadow.pieces[0]!, { e: 6, n: 12 })).toBe(false);
      expect(pointInPolygon(shadow.pieces[1]!, { e: 6, n: 12 })).toBe(false);
      expect(pointInPolygon(U_COURTYARD.footprint, { e: 9, n: 12 })).toBe(true);
    });

    it("leaves the genuinely sunlit part of the courtyard unshaded", () => {
      const shadow = projectPrismShadow(U_COURTYARD, EAST_45, 0);
      if (shadow.kind !== "shadow") throw new Error("expected a shadow");
      // (5,6) is in the courtyard base and so is every point along the 7 m
      // sightline east to (12,6), so nothing blocks the sun -> lit.
      expect(pointInProjectedShadow(shadow, { e: 5, n: 6 })).toBe(false);
      // Contrast: (14,6) is also courtyard floor, but the 7 m tall east wall of
      // the block at e = 20 casts over it.
      expect(pointInProjectedShadow(shadow, { e: 14, n: 6 })).toBe(true);
    });
  });

  it("fills a convex courtyard when the offset exceeds its width", () => {
    const courtyard: Prism = {
      footprint: {
        outer: SQUARE,
        holes: [
          [
            { e: 3, n: 3 },
            { e: 3, n: 7 },
            { e: 7, n: 7 },
            { e: 7, n: 3 },
          ],
        ],
      },
      baseHeight: 0,
      roofHeight: 10,
    };
    const shadow = projectPrismShadow(courtyard, EAST_45, 0);
    if (shadow.kind !== "shadow") throw new Error("expected a shadow");
    // Courtyard is only 4 m wide but the shadow is displaced 10 m, so the walls
    // sweep right over it: the whole courtyard floor is shaded.
    expect(pointInProjectedShadow(shadow, { e: 5, n: 5 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: -9.9, n: 5 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: 5, n: 15 })).toBe(false);
  });

  it("returns none with the sun at or below the minimum altitude", () => {
    const tooLow = { kind: "none", reason: "sun-at-or-below-min-altitude" };
    expect(projectPrismShadow(TOWER, sunAt(-0.1, 0), 0)).toEqual(tooLow);
    expect(projectPrismShadow(TOWER, { e: 1, n: 0, u: 0 }, 0)).toEqual(tooLow);
    // Just below the floor: a sun this low would emit unbounded coordinates.
    expect(projectPrismShadow(TOWER, { e: 1, n: 0, u: EPS_SIN * 0.999 }, 0)).toEqual(
      tooLow,
    );
    // The specific case the epsilon floor exists for.
    expect(projectPrismShadow(TOWER, { e: 1, n: 0, u: 1.1e-9 }, 0)).toEqual(tooLow);
  });

  it("keeps emitted coordinates inside the 1e5 m scale bound at the floor", () => {
    // epsilon.ts justifies its absolute tolerances with a 1e5 m scale bound, and
    // states that an obstacle 100 m above the plane at sin(alt) = EPS_SIN sits
    // exactly at it. Verify with the worst admissible sun.
    const tall: Prism = { ...TOWER, roofHeight: 100 };
    const justAbove = EPS_SIN * 1.0001;
    const sun = {
      e: Math.sqrt(1 - justAbove * justAbove),
      n: 0,
      u: justAbove,
    };
    const shadow = projectPrismShadow(tall, sun, 0);
    if (shadow.kind !== "shadow") throw new Error("expected a shadow");
    let worst = 0;
    for (const piece of shadow.pieces) {
      for (const ring of [piece.outer, ...piece.holes]) {
        for (const v of ring) worst = Math.max(worst, Math.abs(v.e), Math.abs(v.n));
      }
    }
    expect(worst).toBeLessThanOrEqual(1e5);
    expect(worst).toBeGreaterThan(9e4); // the bound really is tight, not slack
  });

  it("returns none when the prism is entirely at or below the plane", () => {
    expect(projectPrismShadow(TOWER, EAST_45, 10)).toEqual({
      kind: "none",
      reason: "prism-at-or-below-plane",
    });
    expect(projectPrismShadow(TOWER, EAST_45, 50)).toEqual({
      kind: "none",
      reason: "prism-at-or-below-plane",
    });
  });

  it("reports nothing in shadow for a none result", () => {
    const none = projectPrismShadow(TOWER, sunAt(-0.5, 0), 0);
    expect(pointInProjectedShadow(none, { e: 0, n: 0 })).toBe(false);
  });

  it("is invariant under permutation of the holes array", () => {
    const holeA = [
      { e: 1, n: 1 },
      { e: 1, n: 3 },
      { e: 3, n: 3 },
      { e: 3, n: 1 },
    ];
    const holeB = [
      { e: 6, n: 6 },
      { e: 6, n: 9 },
      { e: 9, n: 9 },
      { e: 9, n: 6 },
    ];
    const ab: Prism = {
      footprint: { outer: SQUARE, holes: [holeA, holeB] },
      baseHeight: 0,
      roofHeight: 2,
    };
    const ba: Prism = { ...ab, footprint: { outer: SQUARE, holes: [holeB, holeA] } };
    const shadowAb = projectPrismShadow(ab, EAST_45, 0);
    const shadowBa = projectPrismShadow(ba, EAST_45, 0);
    for (let e = -3; e <= 12; e += 0.5) {
      for (let n = 0; n <= 10; n += 0.5) {
        expect(pointInProjectedShadow(shadowAb, { e, n })).toBe(
          pointInProjectedShadow(shadowBa, { e, n }),
        );
      }
    }
  });
});
