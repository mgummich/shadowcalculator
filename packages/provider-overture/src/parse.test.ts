import { describe, expect, it } from "vitest";
import { parseOvertureBuildings } from "./parse.js";

const squareCoords = [
  [0, 0],
  [0.001, 0],
  [0.001, 0.001],
  [0, 0.001],
  [0, 0],
];
const squareGeom = { type: "Polygon", coordinates: [squareCoords] };

const row = (attrs: Record<string, unknown>, geometry: unknown = squareGeom) => ({ geometry, ...attrs });

describe("parseOvertureBuildings", () => {
  it("simple building: explicit height -> correct candidate, quality explicit, method explicit-tag", () => {
    const r = parseOvertureBuildings([row({ id: "08b1234", height: 12 })]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    const c = r.value.candidates[0];
    expect(c?.candidateId).toBe("overture:08b1234");
    expect(c?.baseHeight).toBe(0);
    expect(c?.height?.value).toBe(12);
    expect(c?.height?.method).toBe("explicit-tag");
    expect(c?.height?.quality.level).toBe("explicit");
    expect(c?.height?.quality.issues).toEqual([]);
    expect(c?.footprintQuality.level).toBe("explicit");
    expect(c?.footprint).toEqual(squareGeom);
    expect(c?.source).toMatchObject({ provider: "overture", sourceId: "08b1234" });
  });

  it("missing height: candidate emitted with height undefined, no fallback, no crash", () => {
    const r = parseOvertureBuildings([row({ id: "08b_no_h" })]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    const c = r.value.candidates[0];
    expect(c).toBeDefined();
    expect(c?.height).toBeUndefined();
  });

  it("num_floors-derived height: value, method levels, level derived, assumption text present", () => {
    const r = parseOvertureBuildings([row({ id: "08b_floors", num_floors: 4 })]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    const c = r.value.candidates[0];
    expect(c?.height?.value).toBe(12); // 4 * 3.0 default floor height
    expect(c?.height?.method).toBe("levels");
    expect(c?.height?.quality.level).toBe("derived");
    expect(c?.height?.quality.issues).toEqual(["inferred-height"]);
    expect(c?.height?.quality.assumptions[0]).toContain("num_floors=4");

    const custom = parseOvertureBuildings([row({ id: "08b_floors2", num_floors: 4 })], {
      floorHeightMetres: 2.5,
    });
    expect(custom.ok && custom.value.candidates[0]?.height?.value).toBe(10);
  });

  it("multipart geometry: MultiPolygon passes through intact", () => {
    const multi = {
      type: "MultiPolygon",
      coordinates: [[squareCoords], [squareCoords.map(([x, y]) => [(x ?? 0) + 1, y ?? 0])]],
    };
    const r = parseOvertureBuildings([row({ id: "08b_multi", height: 5 }, multi)]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    expect(r.value.candidates[0]?.footprint).toEqual(multi);
  });

  it("malformed geometry: one bad record fails, others in the batch still parse", () => {
    const unclosedRing = { type: "Polygon", coordinates: [squareCoords.slice(0, 4)] };
    const twoPositionRing = { type: "Polygon", coordinates: [[[0, 0], [1, 1]]] };
    const nonFinite = { type: "Polygon", coordinates: [[[0, 0], [1, 0], [1, NaN], [0, 1], [0, 0]]] };
    const r = parseOvertureBuildings([
      row({ id: "bad1", height: 5 }, unclosedRing),
      row({ id: "bad2", height: 5 }, twoPositionRing),
      row({ id: "bad3", height: 5 }, nonFinite),
      row({ id: "good", height: 5 }),
    ]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.candidates.map((c) => c.candidateId)).toEqual(["overture:good"]);
    expect(r.value.failures).toHaveLength(3);
    expect(r.value.failures.every((f) => f.kind === "malformed-input")).toBe(true);
  });

  it("unsupported geometry: Point/LineString fail naming the type", () => {
    const point = { type: "Point", coordinates: [0, 0] };
    const line = { type: "LineString", coordinates: [[0, 0], [1, 1]] };
    const r = parseOvertureBuildings([row({ id: "pt", height: 5 }, point), row({ id: "ln", height: 5 }, line)]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.candidates).toEqual([]);
    expect(r.value.failures[0]?.detail).toContain("Point");
    expect(r.value.failures[1]?.detail).toContain("LineString");
  });

  it("source metadata: OSM record_id forms produce CrossRef, non-OSM dataset does not", () => {
    const r = parseOvertureBuildings([
      row({
        id: "08b_src",
        height: 5,
        sources: [
          { property: "height", dataset: "OpenStreetMap", record_id: "w123" },
          { property: "geometry", dataset: "OpenStreetMap", record_id: "way/456" },
          { property: "geometry", dataset: "OpenStreetMap", record_id: "r789" },
          { property: "height", dataset: "Microsoft ML Buildings", record_id: "abc" },
        ],
      }),
    ]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    const c = r.value.candidates[0];
    expect(c?.crossRefs).toEqual([
      { provider: "osm", sourceId: "way/123" },
      { provider: "osm", sourceId: "way/456" },
      { provider: "osm", sourceId: "relation/789" },
    ]);

    const noOsm = parseOvertureBuildings([
      row({ id: "08b_no_src", height: 5, sources: [{ property: "height", dataset: "Microsoft", record_id: "x" }] }),
    ]);
    expect(noOsm.ok && noOsm.value.candidates[0]?.crossRefs).toBeUndefined();
  });

  it("container-level garbage: null, a string, {} with no features -> malformed-input", () => {
    expect(parseOvertureBuildings(null).ok).toBe(false);
    expect(parseOvertureBuildings("garbage").ok).toBe(false);
    const r = parseOvertureBuildings({});
    expect(r.ok).toBe(false);
    if (r.ok) return;
    expect(r.failure.kind).toBe("malformed-input");
  });

  it("rejects a record with height <= min_height instead of clamping", () => {
    const r = parseOvertureBuildings([row({ id: "bad_h", height: 5, min_height: 9 })]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.candidates).toEqual([]);
    expect(r.value.failures).toHaveLength(1);
    expect(r.value.failures[0]?.detail).toContain("min_height");
  });

  it("accepts a GeoJSON FeatureCollection of building features", () => {
    const fc = {
      type: "FeatureCollection",
      features: [
        {
          type: "Feature",
          geometry: squareGeom,
          properties: { id: "08b_feat", height: 7, theme: "buildings", type: "building" },
        },
      ],
    };
    const r = parseOvertureBuildings(fc);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.candidates[0]?.candidateId).toBe("overture:08b_feat");
    expect(r.value.candidates[0]?.height?.value).toBe(7);
  });

  it("skips non-building records with a failure, not a crash", () => {
    const r = parseOvertureBuildings([row({ id: "not_a_building", theme: "buildings", type: "part" })]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.candidates).toEqual([]);
    expect(r.value.failures[0]?.detail).toContain("not a building");
  });

  it("roof: known shape mapped, unknown enum -> other, roof_height needs a valid ridgeHeight, absent roof -> no roof object", () => {
    const gabled = parseOvertureBuildings([row({ id: "r1", height: 10, roof_shape: "gabled", roof_height: 13 })]);
    expect(gabled.ok && gabled.value.candidates[0]?.roof).toEqual({
      shape: "gabled",
      ridgeHeight: 13,
      quality: {
        level: "explicit",
        issues: [],
        sources: expect.any(Array),
        // The reference level of `roof_height` is not stated by the schema, so the
        // interpretation travels with the number rather than being implied.
        assumptions: ["roof_height read as an absolute ridge elevation; the schema does not state its reference level"],
      },
    });

    const weird = parseOvertureBuildings([row({ id: "r2", height: 10, roof_shape: "sawtooth" })]);
    expect(weird.ok && weird.value.candidates[0]?.roof?.shape).toBe("other");

    // roof_height below the building height is not fabricated into a ridge.
    const lowRidge = parseOvertureBuildings([row({ id: "r3", height: 10, roof_shape: "flat", roof_height: 5 })]);
    expect(lowRidge.ok && lowRidge.value.candidates[0]?.roof?.ridgeHeight).toBeUndefined();

    const noRoofInfo = parseOvertureBuildings([row({ id: "r4", height: 10 })]);
    expect(noRoofInfo.ok && noRoofInfo.value.candidates[0]?.roof).toBeUndefined();

    const heightOnly = parseOvertureBuildings([row({ id: "r5", height: 10, roof_height: 12 })]);
    expect(heightOnly.ok && heightOnly.value.candidates[0]?.roof).toEqual({
      shape: "unknown",
      ridgeHeight: 12,
      quality: {
        level: "unknown",
        issues: ["unknown-roof"],
        sources: expect.any(Array),
        assumptions: ["roof_height read as an absolute ridge elevation; the schema does not state its reference level"],
      },
    });
  });

  it("rejects a record with a missing or blank id", () => {
    const r = parseOvertureBuildings([row({ height: 5 }), row({ id: "  ", height: 5 })]);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.candidates).toEqual([]);
    expect(r.value.failures).toHaveLength(2);
  });
});
