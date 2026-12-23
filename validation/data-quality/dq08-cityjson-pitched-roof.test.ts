/**
 * DQ-08 — CityJSON pitched roof: ridge recorded, flat-prism extrusion limited.
 *
 * Same fixture geometry as DQ-07: eaves at z=3, ridge at z=5. `deriveRoof`
 * (`packages/provider-cityjson/src/parse.ts`) reports `RoofResult` with
 * `ridgeHeight = 5` (the ridge z minus ground z), ABOVE the eaves height (3
 * m). But `docs/DATA_MODEL.md`/`RoofResult`'s own doc comment
 * (`packages/data-model/src/quality.ts`) are explicit: the CPU engine only
 * ever extrudes a flat prism up to `height` (the eaves), so the ridge is
 * metadata that never changes the building's actual extruded shape. This
 * fixture pins that the selected building's `roofHeight` (baseHeight +
 * height.value, i.e. the flat-prism top) stays at the eaves value and does
 * NOT pick up the ridge, even though the ridge is recorded right next to it.
 */
import { describe, expect, it } from "vitest";
import { parseCityJson } from "@opensun/provider-cityjson";
import { conflateBuildings } from "@opensun/analysis";
import { ORIGIN } from "./helpers.js";

const pitchedRoofDoc = {
  type: "CityJSON" as const,
  version: "1.1",
  CityObjects: {
    "pitched-1": {
      type: "Building",
      attributes: { roofType: "gabled" },
      geometry: [
        {
          type: "Solid",
          lod: "2.2",
          boundaries: [
            [
              [[0, 1, 2, 3]],
              [[0, 1, 5, 4]],
              [[1, 2, 6, 5]],
              [[2, 3, 7, 6]],
              [[3, 0, 4, 7]],
              [[4, 5, 9, 8]],
              [[6, 7, 8, 9]],
            ],
          ],
          semantics: {
            surfaces: [{ type: "GroundSurface" }, { type: "WallSurface" }, { type: "RoofSurface" }],
            values: [[0, 1, 1, 1, 1, 2, 2]],
          },
        },
      ],
    },
  },
  vertices: [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [0, 0, 3],
    [1, 0, 3],
    [1, 1, 3],
    [0, 1, 3],
    [1, 0.5, 5],
    [0, 0.5, 5],
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
};

describe("DQ-08 — CityJSON pitched roof: ridge is metadata, prism stays flat", () => {
  it("candidate: RoofResult gabled, ridgeHeight 5 m above eaves height 3 m, roof quality authoritative (LoD 2)", () => {
    const parsed = parseCityJson(pitchedRoofDoc);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const c = parsed.value.candidates[0]!;
    // Expected selected result (roof metadata).
    expect(c.roof).toBeDefined();
    expect(c.roof!.shape).toBe("gabled");
    expect(c.roof!.ridgeHeight).toBe(5); // ridge z(5) - ground z(0)
    expect(c.roof!.ridgeHeight!).toBeGreaterThan(c.height!.value); // 5 > 3 (eaves)
    // Expected quality: LoD >= 2 roof semantics earn "authoritative".
    expect(c.roof!.quality.level).toBe("authoritative");
    expect(c.roof!.quality.issues).toEqual([]); // shape is known (gabled), not "unknown-roof"
  });

  it("selected building: the limitation — flat-prism roofHeight stays at the eaves, never the ridge", () => {
    const parsed = parseCityJson(pitchedRoofDoc);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const r = conflateBuildings(ORIGIN, parsed.value.candidates);
    const b = r.buildings[0]!;
    // Expected limitation: baseHeight(0) + height.value(3) = 3, NOT 5.
    expect(b.roofHeight).toBe(3);
    expect(b.roofHeight).not.toBe(b.roof!.ridgeHeight);
    // The ridge is still recorded right next to it, for a consumer that wants it.
    expect(b.roof!.ridgeHeight).toBe(5);
    expect(b.quality!.roof!.level).toBe("authoritative");
  });
});
