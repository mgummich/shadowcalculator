/**
 * DQ-07 — CityJSON LoD >= 2 building: height from the LoD geometry.
 *
 * `packages/provider-cityjson/src/parse.ts` `deriveHeight` computes the
 * height from the geometry's own vertical extent (walls, excluding roof
 * surfaces) when no `measuredHeight` attribute is stated. At LoD >= 2 that
 * geometry is treated as authoritative (method `authoritative-lod`, quality
 * level `authoritative` per `HEIGHT_METHOD_LEVEL`); below LoD 2 the same
 * computation only earns `geometry-derived`/`derived`.
 *
 * Fixture geometry: a gabled box, walls (eaves) at z=3, ridge at z=5, LoD
 * "2.2" (leading digit 2 -> lodLevel 2). Eaves height above ground = 3 - 0 =
 * 3 m; this is the value that must come out as the building height (the
 * ridge, at 5 m, is roof metadata only — see DQ-08).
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
              [[0, 1, 2, 3]], // 0: ground
              [[0, 1, 5, 4]], // 1: wall (south)
              [[1, 2, 6, 5]], // 2: wall (east)
              [[2, 3, 7, 6]], // 3: wall (north)
              [[3, 0, 4, 7]], // 4: wall (west)
              [[4, 5, 9, 8]], // 5: roof slope (south)
              [[6, 7, 8, 9]], // 6: roof slope (north)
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
    [0, 0, 0], // 0
    [1, 0, 0], // 1
    [1, 1, 0], // 2
    [0, 1, 0], // 3
    [0, 0, 3], // 4 eave
    [1, 0, 3], // 5 eave
    [1, 1, 3], // 6 eave
    [0, 1, 3], // 7 eave
    [1, 0.5, 5], // 8 ridge
    [0, 0.5, 5], // 9 ridge
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
};

describe("DQ-07 — CityJSON LoD2 height from geometry", () => {
  it("candidate: height 3 m (eaves), method authoritative-lod, level authoritative, names the CityJSON document", () => {
    const parsed = parseCityJson(pitchedRoofDoc);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    expect(parsed.value.candidates).toHaveLength(1);
    const c = parsed.value.candidates[0]!;
    // Expected selected result: 3 - 0 = 3 m (walls up to the eave, not the ridge).
    expect(c.height!.value).toBe(3);
    expect(c.height!.method).toBe("authoritative-lod");
    expect(c.height!.quality.level).toBe("authoritative");
    // Expected provenance: the CityJSON document/object, not a generic source.
    expect(c.height!.quality.sources).toEqual([{ provider: "cityjson", sourceId: "pitched-1", version: "1.1" }]);
    expect(c.source).toEqual({ provider: "cityjson", sourceId: "pitched-1", version: "1.1" });
  });

  it("selected building: value/method/level/provenance survive conflation, no conflicts (single candidate)", () => {
    const parsed = parseCityJson(pitchedRoofDoc);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const r = conflateBuildings(ORIGIN, parsed.value.candidates);
    const b = r.buildings[0]!;
    expect(b.roofHeight).toBe(3);
    expect(b.heightMethod).toBe("authoritative-lod");
    expect(b.heightQuality).toBe("surveyed"); // METHOD_TO_LEGACY[authoritative-lod]
    expect(b.quality!.height.level).toBe("authoritative");
    expect(b.mergedFrom).toEqual([{ provider: "cityjson", sourceId: "pitched-1", version: "1.1" }]);
    expect(b.conflicts).toBeUndefined();
  });
});
