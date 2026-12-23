import { describe, expect, it } from "vitest";
import {
  parseBuildingObstacle,
  parseVegetationObstacle,
  type Failure,
  type Result,
} from "./index.js";

const square = [
  [13.0, 52.0],
  [13.001, 52.0],
  [13.001, 52.001],
  [13.0, 52.001],
  [13.0, 52.0],
];
const hole = [
  [13.0004, 52.0004],
  [13.0006, 52.0004],
  [13.0006, 52.0006],
  [13.0004, 52.0006],
  [13.0004, 52.0004],
];

const building = (over: Record<string, unknown> = {}) => ({
  id: "b1",
  footprint: { type: "Polygon", coordinates: [square] },
  baseHeight: 0,
  roofHeight: 12.5,
  heightQuality: "explicit",
  source: { provider: "osm", sourceId: "way/1" },
  ...over,
});

const tree = (over: Record<string, unknown> = {}) => ({
  id: "v1",
  geometry: { type: "Point", coordinates: [13.0, 52.0] },
  baseHeight: 0,
  topHeight: 9,
  transmission: { direct: 0.25 },
  source: { provider: "osm", sourceId: "node/1" },
  ...over,
});

/** Asserts failure and returns it, so `detail` can be checked. */
function failure(r: Result<unknown>): Failure {
  expect(r.ok).toBe(false);
  if (r.ok) throw new Error("expected a failure");
  return r.failure;
}

function value<T>(r: Result<T>): T {
  if (!r.ok) throw new Error(`expected success, got ${r.failure.detail}`);
  return r.value;
}

describe("parseBuildingObstacle", () => {
  it("carries every field, including provenance, into the output", () => {
    expect(value(parseBuildingObstacle(building()))).toEqual({
      id: "b1",
      footprint: { type: "Polygon", coordinates: [square] },
      baseHeight: 0,
      roofHeight: 12.5,
      heightQuality: "explicit",
      source: { provider: "osm", sourceId: "way/1" },
    });
  });

  it("keeps holes in a multipolygon", () => {
    expect(
      value(parseBuildingObstacle(building({ footprint: { type: "MultiPolygon", coordinates: [[square, hole]] } })))
        .footprint,
    ).toEqual({ type: "MultiPolygon", coordinates: [[square, hole]] });
  });

  it("trims ids and provenance strings", () => {
    const v = value(parseBuildingObstacle(building({ id: "  b1  ", source: { provider: " osm ", sourceId: " way/1 " } })));
    expect(v.id).toBe("b1");
    expect(v.source).toEqual({ provider: "osm", sourceId: "way/1" });
  });

  it("never defaults heightQuality", () => {
    const { heightQuality, ...rest } = building();
    void heightQuality;
    expect(failure(parseBuildingObstacle(rest)).detail).toMatch(/heightQuality: missing or unknown/);
    expect(failure(parseBuildingObstacle(building({ heightQuality: "guessed" }))).detail).toMatch(
      /heightQuality: missing or unknown/,
    );
  });

  const polygon = (coordinates: unknown) => ({ footprint: { type: "Polygon", coordinates } });

  const rejected: ReadonlyArray<[string, Record<string, unknown>, RegExp]> = [
    ["missing roofHeight", { roofHeight: undefined }, /roofHeight: missing or non-finite/],
    ["missing baseHeight", { baseHeight: undefined }, /baseHeight: missing or non-finite/],
    ["roof below base", { baseHeight: 10, roofHeight: 4 }, /roofHeight: 4 must exceed baseHeight 10/],
    ["roof equal to base", { baseHeight: 10, roofHeight: 10 }, /roofHeight: 10 must exceed baseHeight 10/],
    ["blank id", { id: "   " }, /building\.id: missing or blank/],
    ["missing sourceId", { source: { provider: "osm" } }, /source\.sourceId: missing/],
    ["missing source", { source: undefined }, /source: missing provenance/],
    ["unclosed ring", polygon([square.slice(0, 4)]), /ring is not closed/],
    ["ring with 3 positions", polygon([[square[0], square[1], square[0]]]), /ring needs >= 4 positions, got 3/],
    [
      "ring of identical positions",
      polygon([[square[0], square[0], square[0], square[0]]]),
      /ring needs >= 3 distinct positions, got 1/,
    ],
    ["non-finite coordinate", polygon([[[Number.NaN, 52], ...square.slice(1)]]), /non-finite coordinate/],
    ["NaN via null", polygon([[[null, 52], ...square.slice(1)]]), /non-finite coordinate/],
    ["longitude past 180", polygon([[[180.001, 52], ...square.slice(1)]]), /longitude 180\.001 out of range/],
    ["latitude past -90", polygon([[[13, -90.5], ...square.slice(1)]]), /latitude -90\.5 out of range/],
    ["position of one number", polygon([[[13], ...square.slice(1)]]), /position must have 2 or 3 numbers/],
    ["empty polygon coordinates", polygon([]), /polygon needs at least one ring/],
    ["multipolygon of one empty polygon", { footprint: { type: "MultiPolygon", coordinates: [[]] } }, /polygon needs at least one ring/],
    ["empty multipolygon", { footprint: { type: "MultiPolygon", coordinates: [] } }, /MultiPolygon needs at least one polygon/],
    ["MultiPoint footprint", { footprint: { type: "MultiPoint", coordinates: [[13, 52]] } }, /unsupported geometry type "MultiPoint"/],
    ["Point footprint", { footprint: { type: "Point", coordinates: [13, 52] } }, /unsupported geometry type "Point"/],
    ["non-object footprint", { footprint: "POLYGON((0 0))" }, /expected a GeoJSON geometry object/],
  ];

  it.each(rejected)("rejects %s", (_name, over, detail) => {
    const f = failure(parseBuildingObstacle(building(over)));
    expect(f.kind).toBe("malformed-input");
    expect(f.detail).toMatch(detail);
  });

  const accepted: ReadonlyArray<[string, Record<string, unknown>]> = [
    ["lon/lat at the antimeridian and poles", polygon([[[-180, -90], [180, -90], [180, 90], [-180, -90]]])],
    ["3D positions", polygon([[[13, 52, 34], [13.001, 52, 34], [13.001, 52.001, 34], [13, 52, 34]]])],
    ["a negative base height (basement-anchored wall)", { baseHeight: -3, roofHeight: 0.5 }],
    ["an implausibly tall tower (magnitude is the provider's problem)", { roofHeight: 1e12 }],
  ];

  // A valid building parses to exactly its input: nothing dropped, nothing added.
  it.each(accepted)("accepts %s", (_name, over) => {
    expect(value(parseBuildingObstacle(building(over)))).toEqual(building(over));
  });

  it.each(["surveyed", "explicit", "derived", "levels", "inferred", "default"])("accepts heightQuality %s", (q) => {
    expect(value(parseBuildingObstacle(building({ heightQuality: q }))).heightQuality).toBe(q);
  });

  it("rejects non-object input", () => {
    expect(failure(parseBuildingObstacle(null)).detail).toMatch(/building: expected an object/);
    expect(failure(parseBuildingObstacle([building()])).detail).toMatch(/building: expected an object/);
  });
});

describe("parseVegetationObstacle", () => {
  it("carries every field, including provenance and phenology, into the output", () => {
    expect(value(parseVegetationObstacle(tree({ phenology: { leafOnStart: 110, leafOnEnd: 300 } })))).toEqual({
      id: "v1",
      geometry: { type: "Point", coordinates: [13.0, 52.0] },
      baseHeight: 0,
      topHeight: 9,
      transmission: { direct: 0.25 },
      phenology: { leafOnStart: 110, leafOnEnd: 300 },
      source: { provider: "osm", sourceId: "node/1" },
    });
  });

  it("omits phenology when it is absent or empty", () => {
    for (const phenology of [undefined, null, {}]) {
      const v = value(parseVegetationObstacle(tree({ phenology })));
      expect("phenology" in v).toBe(false);
    }
  });

  it("accepts a leaf-on window that wraps the year", () => {
    expect(value(parseVegetationObstacle(tree({ phenology: { leafOnStart: 300, leafOnEnd: 110 } }))).phenology)
      .toEqual({ leafOnStart: 300, leafOnEnd: 110 });
  });

  it("keeps equal leaf-on bounds as a zero-length window", () => {
    expect(value(parseVegetationObstacle(tree({ phenology: { leafOnStart: 110, leafOnEnd: 110 } }))).phenology)
      .toEqual({ leafOnStart: 110, leafOnEnd: 110 });
  });

  const rejected: ReadonlyArray<[string, Record<string, unknown>, RegExp]> = [
    ["transmission above 1", { transmission: { direct: 1.4 } }, /transmission\.direct: 1\.4 out of range 0\.\.1/],
    ["transmission below 0", { transmission: { direct: -0.1 } }, /transmission\.direct: -0\.1 out of range 0\.\.1/],
    ["missing transmission", { transmission: undefined }, /transmission: missing/],
    ["non-finite transmission", { transmission: { direct: "0.5" } }, /transmission\.direct: missing or non-finite/],
    ["top equal to base", { baseHeight: 4, topHeight: 4 }, /topHeight: 4 must exceed baseHeight 4/],
    ["day-of-year 0", { phenology: { leafOnStart: 0, leafOnEnd: 300 } }, /leafOnStart: day-of-year 0 out of range 1\.\.366/],
    ["day-of-year 367", { phenology: { leafOnStart: 110, leafOnEnd: 367 } }, /leafOnEnd: day-of-year 367 out of range 1\.\.366/],
    ["fractional day-of-year", { phenology: { leafOnStart: 12.5, leafOnEnd: 300 } }, /leafOnStart: day-of-year must be an integer/],
    ["half-specified leaf-on window", { phenology: { leafOnStart: 110 } }, /leafOnStart and leafOnEnd must be given together/],
    ["non-object phenology", { phenology: 110 }, /phenology: expected an object/],
    ["single-position LineString", { geometry: { type: "LineString", coordinates: [square[0]] } }, /LineString needs >= 2 positions/],
    ["MultiPoint geometry", { geometry: { type: "MultiPoint", coordinates: [[13, 52]] } }, /unsupported geometry type "MultiPoint"/],
  ];

  it.each(rejected)("rejects %s", (_name, over, detail) => {
    const f = failure(parseVegetationObstacle(tree(over)));
    expect(f.kind).toBe("malformed-input");
    expect(f.detail).toMatch(detail);
  });

  const accepted: ReadonlyArray<[string, Record<string, unknown>]> = [
    ["opaque canopy (direct 0)", { transmission: { direct: 0 } }],
    ["fully transparent canopy (direct 1)", { transmission: { direct: 1 } }],
    ["day-of-year bounds 1 and 366", { phenology: { leafOnStart: 1, leafOnEnd: 366 } }],
    ["a hedge as a LineString", { geometry: { type: "LineString", coordinates: [square[0], square[1]] } }],
    ["a wood as a Polygon", { geometry: { type: "Polygon", coordinates: [square] } }],
  ];

  it.each(accepted)("accepts %s", (_name, over) => {
    expect(value(parseVegetationObstacle(tree(over)))).toEqual(tree(over));
  });

  it("rejects non-object input", () => {
    expect(failure(parseVegetationObstacle("tree")).detail).toMatch(/vegetation: expected an object/);
  });
});
