import { describe, expect, it } from "vitest";
import { rayVsPrism, rayVsSegment2d } from "./ray.js";
import type { Prism, Vec3 } from "./types.js";

const EAST = { e: 1, n: 0 };

describe("rayVsSegment2d", () => {
  it("hits a perpendicular segment at the exact distance", () => {
    const hit = rayVsSegment2d(
      { e: 0, n: 0 },
      EAST,
      { e: 5, n: -1 },
      { e: 5, n: 1 },
    );
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(5, 12);
    expect(hit.s).toBeCloseTo(0.5, 12);
  });

  it("misses a segment behind the origin", () => {
    expect(
      rayVsSegment2d({ e: 0, n: 0 }, EAST, { e: -5, n: -1 }, { e: -5, n: 1 })
        .kind,
    ).toBe("miss");
  });

  it("misses a segment the ray passes beside", () => {
    expect(
      rayVsSegment2d({ e: 0, n: 0 }, EAST, { e: 5, n: 1 }, { e: 5, n: 2 }).kind,
    ).toBe("miss");
  });

  it("misses a parallel segment, collinear or not", () => {
    expect(
      rayVsSegment2d({ e: 0, n: 0 }, EAST, { e: 1, n: 0 }, { e: 2, n: 0 }).kind,
    ).toBe("miss");
    expect(
      rayVsSegment2d({ e: 0, n: 0 }, EAST, { e: 1, n: 3 }, { e: 2, n: 3 }).kind,
    ).toBe("miss");
  });

  it("misses a degenerate (zero-length) segment", () => {
    expect(
      rayVsSegment2d({ e: 0, n: 0 }, EAST, { e: 5, n: 0 }, { e: 5, n: 0 }).kind,
    ).toBe("miss");
  });

  it("hits a segment endpoint at s = 0", () => {
    const hit = rayVsSegment2d(
      { e: 0, n: 0 },
      EAST,
      { e: 5, n: 0 },
      { e: 5, n: 3 },
    );
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(5, 12);
    expect(hit.s).toBeCloseTo(0, 12);
  });
});

/** Unit cube: footprint [1,2]x[0,1], u in [0,1]. Nearest face is e = 1. */
const CUBE: Prism = {
  footprint: {
    outer: [
      { e: 1, n: 0 },
      { e: 2, n: 0 },
      { e: 2, n: 1 },
      { e: 1, n: 1 },
    ],
    holes: [],
  },
  baseHeight: 0,
  roofHeight: 1,
};

const at = (e: number, n: number, u: number): Vec3 => ({ e, n, u });
const unit = (v: Vec3): Vec3 => {
  const m = Math.hypot(v.e, v.n, v.u);
  return { e: v.e / m, n: v.n / m, u: v.u / m };
};

describe("rayVsPrism", () => {
  it("hits the near wall of a unit box at the known distance", () => {
    const hit = rayVsPrism(at(-3, 0.5, 0.5), at(1, 0, 0), CUBE);
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(4, 12);
  });

  it("misses when aimed beside the box", () => {
    expect(rayVsPrism(at(-3, 5, 0.5), at(1, 0, 0), CUBE).kind).toBe("miss");
  });

  it("misses when passing over the roof", () => {
    expect(rayVsPrism(at(-3, 0.5, 2), at(1, 0, 0), CUBE).kind).toBe("miss");
  });

  it("misses when the box is behind the ray", () => {
    expect(rayVsPrism(at(-3, 0.5, 0.5), at(-1, 0, 0), CUBE).kind).toBe("miss");
  });

  it("hits the roof plane at the analytic distance", () => {
    // From (1.5, 0.5, 5) straight down: roof at u = 1, so t = 4.
    const hit = rayVsPrism(at(1.5, 0.5, 5), at(0, 0, -1), CUBE);
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(4, 12);
  });

  it("hits the roof on a 45 degree diagonal at sqrt(2)", () => {
    // From (0.5, 0.5, 2) heading (+e, -u) at 45 deg: reaches e = 1.5, u = 1.
    const hit = rayVsPrism(at(0.5, 0.5, 2), unit(at(1, 0, -1)), CUBE);
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(Math.SQRT2, 12);
  });

  it("returns the exit face when the ray starts inside the solid", () => {
    const hit = rayVsPrism(at(1.25, 0.5, 0.5), at(1, 0, 0), CUBE);
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(0.75, 12);
  });

  it("hits the roof when the origin is inside the footprint but above the roof", () => {
    const hit = rayVsPrism(at(1.5, 0.5, 3), at(0, 0, -1), CUBE);
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(2, 12);
  });

  it("misses going up from inside the footprint above the roof", () => {
    expect(rayVsPrism(at(1.5, 0.5, 3), at(0, 0, 1), CUBE).kind).toBe("miss");
  });

  it("still hits when the ray is parallel to a wall (grazing the side)", () => {
    // Travelling +n along e = 1.5, parallel to both e-walls; enters the n = 0 wall.
    const hit = rayVsPrism(at(1.5, -2, 0.5), at(0, 1, 0), CUBE);
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(2, 12);
  });

  it("hits a corner exactly", () => {
    const hit = rayVsPrism(at(0, -1, 0.5), unit(at(1, 1, 0)), CUBE);
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(Math.SQRT2, 9);
  });

  it("picks the nearest wall even when it is LAST in ring order", () => {
    // CUBE's ring is [(1,0),(2,0),(2,1),(1,1)], so edges are enumerated
    // west, south, east, north. A ray from the north hits the north wall (t=4,
    // enumerated LAST) before the south wall (t=5, enumerated second).
    const hit = rayVsPrism(at(1.5, 5, 0.5), at(0, -1, 0), CUBE);
    expect(hit.kind).toBe("hit");
    if (hit.kind !== "hit") return;
    expect(hit.t).toBeCloseTo(4, 12);
  });

  it("does not occlude an observer standing on its own roof", () => {
    // Rooftop sun-visibility query: origin exactly on the roof plane, inside the
    // footprint, looking up at a 45 degree sun.
    const up45 = unit(at(1, 0, 1));
    expect(rayVsPrism(at(1.5, 0.5, 1), up45, CUBE).kind).toBe("miss");
    expect(rayVsPrism(at(1.5, 0.5, 1), at(0, 0, 1), CUBE).kind).toBe("miss");
    // A hair above the roof must agree with exactly on it.
    expect(rayVsPrism(at(1.5, 0.5, 1 + 1e-9), up45, CUBE).kind).toBe("miss");
    // Looking down from the roof still enters the solid at t = 0.
    const down = rayVsPrism(at(1.5, 0.5, 1), at(0, 0, -1), CUBE);
    expect(down.kind).toBe("hit");
    if (down.kind !== "hit") return;
    expect(down.t).toBe(0);
  });

  it("does not occlude an observer standing on the base plane looking down", () => {
    expect(rayVsPrism(at(1.5, 0.5, 0), at(0, 0, -1), CUBE).kind).toBe("miss");
    const up = rayVsPrism(at(1.5, 0.5, 0), at(0, 0, 1), CUBE);
    expect(up.kind).toBe("hit");
    if (up.kind !== "hit") return;
    expect(up.t).toBe(0);
  });

  describe("courtyard prism", () => {
    // 10x10 block, u in [0,10], with a 4x4 courtyard at [3,7]x[3,7].
    const courtyard: Prism = {
      footprint: {
        outer: [
          { e: 0, n: 0 },
          { e: 10, n: 0 },
          { e: 10, n: 10 },
          { e: 0, n: 10 },
        ],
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

    it("hits the inward-facing courtyard wall from inside the courtyard", () => {
      // From the middle of the courtyard heading east: the hole wall at e = 7 is
      // 2 m away, the outer wall at e = 10 is 5 m away. Must report 2.
      const hit = rayVsPrism(at(5, 5, 5), at(1, 0, 0), courtyard);
      expect(hit.kind).toBe("hit");
      if (hit.kind !== "hit") return;
      expect(hit.t).toBeCloseTo(2, 12);
    });

    it("hits the courtyard wall on a diagonal at the analytic distance", () => {
      // From (4,4,5) towards +e+n at 45 deg: reaches the n = 7 hole wall after
      // 3 m of northing, i.e. t = 3*sqrt(2).
      const hit = rayVsPrism(at(4, 4, 5), unit(at(1, 1, 0)), courtyard);
      expect(hit.kind).toBe("hit");
      if (hit.kind !== "hit") return;
      expect(hit.t).toBeCloseTo(3 * Math.SQRT2, 12);
    });

    it("does not hit through a courtyard hole", () => {
      // Straight down into the courtyard: no roof there, and a vertical ray
      // crosses no wall -> miss.
      expect(rayVsPrism(at(5, 5, 20), at(0, 0, -1), courtyard).kind).toBe("miss");
      // Straight down onto the roof: hit at t = 10.
      const roof = rayVsPrism(at(1, 1, 20), at(0, 0, -1), courtyard);
      expect(roof.kind).toBe("hit");
      if (roof.kind !== "hit") return;
      expect(roof.t).toBeCloseTo(10, 12);
    });
  });

  it("is invariant under permutation of the holes array", () => {
    const holeA = [
      { e: 1, n: 1 },
      { e: 1, n: 3 },
      { e: 3, n: 3 },
      { e: 3, n: 1 },
    ];
    const holeB = [
      { e: 6, n: 1 },
      { e: 6, n: 3 },
      { e: 8, n: 3 },
      { e: 8, n: 1 },
    ];
    const outer = [
      { e: 0, n: 0 },
      { e: 10, n: 0 },
      { e: 10, n: 10 },
      { e: 0, n: 10 },
    ];
    const ab: Prism = {
      footprint: { outer, holes: [holeA, holeB] },
      baseHeight: 0,
      roofHeight: 5,
    };
    const ba: Prism = { ...ab, footprint: { outer, holes: [holeB, holeA] } };
    // Cast eastwards along n = 2, which crosses both courtyards.
    for (const e of [-1, 2, 4, 7, 9]) {
      expect(rayVsPrism(at(e, 2, 2), at(1, 0, 0), ab)).toEqual(
        rayVsPrism(at(e, 2, 2), at(1, 0, 0), ba),
      );
    }
  });
});
