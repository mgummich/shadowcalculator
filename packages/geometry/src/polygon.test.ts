import { describe, expect, it } from "vitest";
import {
  aabbOfRing,
  locatePointInRing,
  pointInPolygon,
  pointOnSegment,
  ringOrientation,
  signedArea,
} from "./polygon.js";
import type { PolygonWithHoles, Ring } from "./types.js";

const SQUARE_CCW: Ring = [
  { e: 0, n: 0 },
  { e: 10, n: 0 },
  { e: 10, n: 10 },
  { e: 0, n: 10 },
];
const SQUARE_CW: Ring = [...SQUARE_CCW].reverse();

describe("signedArea", () => {
  it("gives +100 for a 10x10 ccw square", () => {
    expect(signedArea(SQUARE_CCW)).toBe(100);
  });

  it("gives -100 for the same square wound cw", () => {
    expect(signedArea(SQUARE_CW)).toBe(-100);
  });

  it("gives 6 for the 3-4-5 right triangle", () => {
    expect(
      signedArea([
        { e: 0, n: 0 },
        { e: 4, n: 0 },
        { e: 0, n: 3 },
      ]),
    ).toBe(6);
  });

  it("gives 0 for collinear vertices", () => {
    expect(
      signedArea([
        { e: 0, n: 0 },
        { e: 1, n: 1 },
        { e: 2, n: 2 },
        { e: 3, n: 3 },
      ]),
    ).toBe(0);
  });
});

describe("ringOrientation", () => {
  it("classifies winding and degeneracy", () => {
    expect(ringOrientation(SQUARE_CCW)).toBe("ccw");
    expect(ringOrientation(SQUARE_CW)).toBe("cw");
    expect(
      ringOrientation([
        { e: 0, n: 0 },
        { e: 1, n: 0 },
        { e: 2, n: 0 },
      ]),
    ).toBe("degenerate");
    expect(ringOrientation([])).toBe("degenerate");
  });
});

describe("pointOnSegment", () => {
  const a = { e: 0, n: 0 };
  const b = { e: 10, n: 0 };
  it("accepts interior, endpoints and rejects off/beyond", () => {
    expect(pointOnSegment(a, b, { e: 5, n: 0 })).toBe(true);
    expect(pointOnSegment(a, b, a)).toBe(true);
    expect(pointOnSegment(a, b, b)).toBe(true);
    expect(pointOnSegment(a, b, { e: 5, n: 1e-3 })).toBe(false);
    expect(pointOnSegment(a, b, { e: 10.001, n: 0 })).toBe(false);
  });

  it("treats a zero-length segment as a point", () => {
    expect(pointOnSegment(a, a, a)).toBe(true);
    expect(pointOnSegment(a, a, { e: 1, n: 0 })).toBe(false);
  });
});

describe("locatePointInRing", () => {
  it("locates inside, outside and boundary", () => {
    expect(locatePointInRing(SQUARE_CCW, { e: 5, n: 5 })).toBe("inside");
    expect(locatePointInRing(SQUARE_CCW, { e: 15, n: 5 })).toBe("outside");
    expect(locatePointInRing(SQUARE_CCW, { e: 0, n: 5 })).toBe("boundary");
    expect(locatePointInRing(SQUARE_CCW, { e: 10, n: 10 })).toBe("boundary");
  });

  it("is orientation-agnostic", () => {
    expect(locatePointInRing(SQUARE_CW, { e: 5, n: 5 })).toBe("inside");
  });

  it("handles a vertex-level ray (n exactly on a vertex)", () => {
    // Ray at n = 10 grazes the top edge of the diamond's two upper vertices.
    const diamond: Ring = [
      { e: 0, n: 0 },
      { e: 10, n: 10 },
      { e: 0, n: 20 },
      { e: -10, n: 10 },
    ];
    expect(locatePointInRing(diamond, { e: 0, n: 10 })).toBe("inside");
    expect(locatePointInRing(diamond, { e: -20, n: 10 })).toBe("outside");
    expect(locatePointInRing(diamond, { e: 20, n: 10 })).toBe("outside");
  });

  it("returns outside for a degenerate ring away from it", () => {
    const collinear: Ring = [
      { e: 0, n: 0 },
      { e: 10, n: 0 },
      { e: 5, n: 0 },
    ];
    expect(locatePointInRing(collinear, { e: 5, n: 1 })).toBe("outside");
    expect(locatePointInRing(collinear, { e: 5, n: 0 })).toBe("boundary");
  });
});

describe("pointInPolygon with a hole", () => {
  // 10x10 square with a 4x4 hole centred at (5,5): area 100 - 16 = 84.
  const donut: PolygonWithHoles = {
    outer: SQUARE_CCW,
    holes: [
      [
        { e: 3, n: 3 },
        { e: 3, n: 7 },
        { e: 7, n: 7 },
        { e: 7, n: 3 },
      ],
    ],
  };

  it("has the expected ring areas", () => {
    expect(signedArea(donut.outer)).toBe(100);
    expect(Math.abs(signedArea(donut.holes[0]!))).toBe(16);
  });

  it("is inside the material, outside the hole", () => {
    expect(pointInPolygon(donut, { e: 1, n: 1 })).toBe(true);
    expect(pointInPolygon(donut, { e: 5, n: 5 })).toBe(false);
    expect(pointInPolygon(donut, { e: 5, n: 8 })).toBe(true);
    expect(pointInPolygon(donut, { e: 11, n: 5 })).toBe(false);
  });

  it("counts both outer and hole boundaries as inside", () => {
    expect(pointInPolygon(donut, { e: 0, n: 5 })).toBe(true);
    expect(pointInPolygon(donut, { e: 3, n: 5 })).toBe(true);
  });
});

describe("aabbOfRing", () => {
  it("bounds the ring", () => {
    expect(aabbOfRing(SQUARE_CCW)).toEqual({
      minE: 0,
      minN: 0,
      maxE: 10,
      maxN: 10,
    });
  });

  it("is undefined for an empty ring", () => {
    expect(aabbOfRing([])).toBeUndefined();
  });
});
