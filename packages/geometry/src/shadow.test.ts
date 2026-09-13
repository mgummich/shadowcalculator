import { describe, expect, it } from "vitest";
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

  it("fills a courtyard's shadow-hole with the swept hole walls", () => {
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

  it("returns none with the sun below or on the horizon", () => {
    expect(projectPrismShadow(TOWER, sunAt(-0.1, 0), 0)).toEqual({
      kind: "none",
      reason: "sun-at-or-below-horizon",
    });
    expect(projectPrismShadow(TOWER, { e: 1, n: 0, u: 0 }, 0)).toEqual({
      kind: "none",
      reason: "sun-at-or-below-horizon",
    });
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

  it("is deterministic", () => {
    expect(projectPrismShadow(TOWER, EAST_45, 0)).toEqual(
      projectPrismShadow(TOWER, EAST_45, 0),
    );
  });
});
