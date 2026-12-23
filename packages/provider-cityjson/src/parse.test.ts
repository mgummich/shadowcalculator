import { describe, expect, it } from "vitest";
import {
  absoluteElevationDoc,
  boxDoc,
  buildingPartDoc,
  invalidGeometryDoc,
  multiBuildingDoc,
  pitchedRoofDoc,
  transformDoc,
  unsupportedCrsDoc,
} from "./fixtures.js";
import { parseCityJson } from "./parse.js";

describe("box (LoD1 solid, no semantics)", () => {
  it("derives footprint, height and method from the geometry", () => {
    const r = parseCityJson(boxDoc);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    expect(r.value.candidates).toHaveLength(1);
    const c = r.value.candidates[0]!;
    expect(c.candidateId).toBe("cityjson:box-1");
    expect(c.footprint).toEqual({
      type: "Polygon",
      coordinates: [
        [
          [0, 0],
          [0.001, 0],
          [0.001, 0.001],
          [0, 0.001],
          [0, 0],
        ],
      ],
    });
    expect(c.baseHeight).toBe(0);
    expect(c.height?.value).toBe(5);
    expect(c.height?.method).toBe("geometry-derived"); // lod "1.2" -> level 1
    expect(c.footprintQuality.level).toBe("derived"); // no GroundSurface semantics
    expect(c.roof).toBeUndefined(); // no RoofSurface semantics at LoD1
  });
});

describe("pitched roof (LoD2 solid with semantics)", () => {
  it("reports authoritative-lod height at eaves and a taller ridge", () => {
    const r = parseCityJson(pitchedRoofDoc);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    const c = r.value.candidates[0]!;
    expect(c.height?.method).toBe("authoritative-lod");
    expect(c.height?.value).toBe(3); // eaves, not the ridge
    expect(c.footprintQuality.level).toBe("authoritative"); // GroundSurface semantics
    expect(c.roof).toBeDefined();
    expect(c.roof?.shape).toBe("gabled");
    expect(c.roof?.ridgeHeight).toBe(5);
    expect(c.roof?.ridgeHeight).toBeGreaterThan(c.height!.value);
    expect(c.roof?.quality.level).toBe("authoritative");
  });
});

describe("building part", () => {
  it("links a BuildingPart to its parent Building; the parent yields no candidate of its own", () => {
    const r = parseCityJson(buildingPartDoc);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    expect(r.value.candidates).toHaveLength(1);
    const c = r.value.candidates[0]!;
    expect(c.candidateId).toBe("cityjson:part-a");
    expect(c.isPart).toBe(true);
    expect(c.height?.method).toBe("explicit-tag");
    expect(c.height?.value).toBe(6);
    expect(c.footprintQuality.assumptions.some((a) => a.includes("BuildingPart of parent"))).toBe(true);
  });

  it("a Building with BOTH its own geometry and BuildingParts yields two obstacles, each naming the other", () => {
    const solid = (lod: string) => [{ type: "Solid", lod, boundaries: [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]] }];
    const r = parseCityJson({
      type: "CityJSON",
      version: "1.1",
      CityObjects: {
        parent: { type: "Building", children: ["part-a"], geometry: solid("1") },
        "part-a": { type: "BuildingPart", parents: ["parent"], geometry: solid("2") },
      },
      vertices: [
        [0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0],
        [0, 0, 4], [1, 0, 4], [1, 1, 4], [0, 1, 4],
      ],
      transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
    });
    if (!r.ok) throw new Error(r.failure.detail);

    // The envelope's own geometry is NOT dropped (that could lose a real building) and the
    // parts are not merged into it (that would erase a stepped silhouette). The duplication
    // is instead stated on both records, so it cannot be mistaken for two buildings.
    expect(r.value.candidates).toHaveLength(2);
    const parent = r.value.candidates.find((c) => c.candidateId === "cityjson:parent")!;
    const part = r.value.candidates.find((c) => c.candidateId === "cityjson:part-a")!;
    expect(parent.footprintQuality.assumptions.some((a) => a.includes("BuildingPart children (part-a)"))).toBe(true);
    expect(part.footprintQuality.assumptions.some((a) => a.includes("BuildingPart of parent"))).toBe(true);
    // Each keeps the LoD its own geometry declares.
    expect(parent.height?.method).toBe("geometry-derived");
    expect(part.height?.method).toBe("authoritative-lod");
  });
});

describe("ground surface provenance", () => {
  it("names the lowest-z / largest-area rule when no GroundSurface semantics exist, and stays silent when they do", () => {
    // boxDoc is an LoD1 solid with no semantics: the footprint is a guess.
    const guessed = parseCityJson(boxDoc);
    if (!guessed.ok) throw new Error(guessed.failure.detail);
    expect(
      guessed.value.candidates[0]?.footprintQuality.assumptions.some((a) => a.includes("lowest-z / largest-area rule")),
    ).toBe(true);

    // pitchedRoofDoc tags a GroundSurface: nothing is guessed, so nothing is claimed.
    const tagged = parseCityJson(pitchedRoofDoc);
    if (!tagged.ok) throw new Error(tagged.failure.detail);
    expect(
      tagged.value.candidates[0]?.footprintQuality.assumptions.some((a) => a.includes("lowest-z / largest-area rule")),
    ).toBe(false);
  });
});

describe("multi-building file", () => {
  it("parses both buildings and silently skips the non-building CityObject", () => {
    const r = parseCityJson(multiBuildingDoc);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    expect(r.value.candidates).toHaveLength(2);
    expect(r.value.candidates.map((c) => c.candidateId).sort()).toEqual(["cityjson:b-1", "cityjson:b-2"]);
  });
});

describe("invalid geometry", () => {
  it("fails the two bad objects individually and still parses the good one", () => {
    const r = parseCityJson(invalidGeometryDoc);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.candidates).toHaveLength(1);
    expect(r.value.candidates[0]?.candidateId).toBe("cityjson:good");
    expect(r.value.failures).toHaveLength(2);
    const details = r.value.failures.map((f) => f.detail);
    expect(details.some((d) => d.includes("99"))).toBe(true);
    expect(details.some((d) => d.includes(">= 3"))).toBe(true);
  });
});

describe("transform", () => {
  it("applies scale and translate to the quantised integer vertices", () => {
    const r = parseCityJson(transformDoc);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    const fp = r.value.candidates[0]?.footprint;
    expect(fp).toEqual({
      type: "Polygon",
      coordinates: [
        [
          [13.5, 52.25],
          [13.51, 52.25],
          [13.51, 52.26],
          [13.5, 52.26],
          [13.5, 52.25],
        ],
      ],
    });
  });
});

describe("absolute elevation", () => {
  it("keeps baseHeight ground-relative even at 500 m absolute elevation", () => {
    const r = parseCityJson(absoluteElevationDoc);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    const c = r.value.candidates[0]!;
    expect(c.baseHeight).toBe(0);
    expect(c.height?.value).toBe(4);
    expect(c.height?.quality.assumptions.some((a) => a.includes("minZ=500.00"))).toBe(true);
  });

  it("states the survey assumption behind an LoD >= 2 `authoritative` height", () => {
    // The method is decided by the LoD number alone and no CityJSON document says how
    // its geometry was obtained, so the claim is an assumption and must travel with it.
    // Same cube as `boxDoc`; only the declared LoD differs.
    const cube = (lod: string) => ({
      ...boxDoc,
      CityObjects: {
        ...boxDoc.CityObjects,
        "box-1": {
          ...(boxDoc.CityObjects["box-1"] as Record<string, unknown>),
          geometry: [{ type: "Solid", lod, boundaries: [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]] }],
        },
      },
    });

    const r = parseCityJson(cube("2"));
    if (!r.ok) throw new Error(r.failure.detail);
    const c = r.value.candidates[0]!;
    expect(c.height?.method).toBe("authoritative-lod");
    expect(c.height?.quality.level).toBe("authoritative");
    expect(
      c.height?.quality.assumptions.some((a) => a.includes("the document does not state how its geometry was obtained")),
    ).toBe(true);

    // An LoD 1 extent claims only `derived`, so no survey assumption is made at all.
    const r1 = parseCityJson(cube("1"));
    if (!r1.ok) throw new Error(r1.failure.detail);
    expect(r1.value.candidates[0]?.height?.method).toBe("geometry-derived");
    expect(r1.value.candidates[0]?.height?.quality.level).toBe("derived");
    expect(
      r1.value.candidates[0]?.height?.quality.assumptions.some((a) => a.includes("surveyed/cadastral")),
    ).toBe(false);
  });
});

describe("CRS policy", () => {
  it("rejects a projected CRS instead of silently misplacing geometry", () => {
    const r = parseCityJson(unsupportedCrsDoc);
    expect(r.ok).toBe(false);
    if (r.ok) return;
    expect(r.failure.kind).toBe("unsupported-capability");
    expect(r.failure.detail).toContain("7415");
  });
});

describe("non-CityJSON input", () => {
  it("rejects a document that is not CityJSON at all", () => {
    for (const bad of [{ foo: 1 }, null, { type: "GeoJSON" }, { type: "CityJSON" }, { type: "CityJSON", version: "1.1" }]) {
      const r = parseCityJson(bad);
      expect(r.ok).toBe(false);
      if (!r.ok) expect(r.failure.kind).toBe("malformed-input");
    }
  });
});
