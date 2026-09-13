import { describe, expect, it } from "vitest";
import { parseLengthMetres } from "./length.js";
import { parseOverpassJson } from "./parse.js";

// Hand-written Overpass fixtures. No network anywhere in this file.
const node = (id: number, lon: number, lat: number, tags?: Record<string, string>) => ({
  type: "node",
  id,
  lon,
  lat,
  ...(tags ? { tags } : {}),
});
const way = (id: number, nodes: number[], tags?: Record<string, string>) => ({
  type: "way",
  id,
  nodes,
  ...(tags ? { tags } : {}),
});
const relation = (
  id: number,
  members: { type: string; ref: number; role: string }[],
  tags: Record<string, string>,
) => ({ type: "relation", id, members, tags });

/** Unit square of nodes 1..4 at the origin. */
const squareNodes = [node(1, 0, 0), node(2, 0.001, 0), node(3, 0.001, 0.001), node(4, 0, 0.001)];
const squareWay = (tags: Record<string, string>) => way(10, [1, 2, 3, 4, 1], tags);

const parseBuilding = (tags: Record<string, string>, options = {}) => {
  const r = parseOverpassJson({ elements: [...squareNodes, squareWay(tags)] }, options);
  if (!r.ok) throw new Error(r.failure.detail);
  return r.value;
};

describe("parseLengthMetres", () => {
  it("reads bare metres and explicit metre units", () => {
    expect(parseLengthMetres("12")).toBe(12);
    expect(parseLengthMetres("12.5")).toBe(12.5);
    expect(parseLengthMetres("12 m")).toBe(12);
    expect(parseLengthMetres("12m")).toBe(12);
    expect(parseLengthMetres("12 metres")).toBe(12);
  });

  it("reads feet and feet+inches", () => {
    expect(parseLengthMetres("12'")).toBeCloseTo(3.6576, 6);
    expect(parseLengthMetres("12 ft")).toBeCloseTo(3.6576, 6);
    expect(parseLengthMetres(`12'6"`)).toBeCloseTo(3.8100, 6);
  });

  it("rejects nonsense instead of guessing", () => {
    for (const s of ["", "high", "about 12", "12-15", "12 storeys", "~12", "12 m or so"])
      expect(parseLengthMetres(s)).toBeUndefined();
  });

  it("does not read a comma as a decimal separator", () => {
    // "1,234" as 1.234 m would be a 1000x error labelled "explicit".
    expect(parseLengthMetres("1,234")).toBeUndefined();
    expect(parseLengthMetres("12,5")).toBeUndefined();
  });
});

describe("building height resolution", () => {
  it("height -> explicit", () => {
    const b = parseBuilding({ building: "house", height: "12" }).buildings[0];
    expect(b?.roofHeight).toBe(12);
    expect(b?.heightQuality).toBe("explicit");
  });

  it("building:height -> explicit, feet converted", () => {
    const b = parseBuilding({ building: "yes", "building:height": "40'" }).buildings[0];
    expect(b?.roofHeight).toBeCloseTo(12.192, 6);
    expect(b?.heightQuality).toBe("explicit");
  });

  it("building:levels -> levels, using the configured floor height", () => {
    const b = parseBuilding({ building: "yes", "building:levels": "3" }).buildings[0];
    expect(b?.roofHeight).toBe(9);
    expect(b?.heightQuality).toBe("levels");
    const custom = parseBuilding({ building: "yes", "building:levels": "3" }, { floorHeightMetres: 4 });
    expect(custom.buildings[0]?.roofHeight).toBe(12);
  });

  it("prefers building:levels over the building-type table", () => {
    const b = parseBuilding({ building: "house", "building:levels": "4" }).buildings[0];
    expect(b?.roofHeight).toBe(12); // not 6 m from the "house" row
    expect(b?.heightQuality).toBe("levels");
  });

  it("rejects a levels value that is not a plain decimal", () => {
    for (const raw of ["0x10", "1e3", "3+", "many", "3 levels"]) {
      const r = parseBuilding({ building: "yes", "building:levels": raw });
      expect(r.buildings).toHaveLength(0);
      expect(r.failures[0]?.detail).toContain(raw);
    }
    // basements are the one place a negative count is meaningful
    const basement = parseBuilding({
      building: "yes",
      height: "9",
      "building:min_level": "-1",
    }).buildings[0];
    expect(basement?.baseHeight).toBe(-3);
    expect(parseBuilding({ building: "yes", "building:min_level": "0x2" }).failures).toHaveLength(1);
    expect(parseBuilding({ building: "yes", "building:levels": "-2" }).failures).toHaveLength(1);
  });

  it("building type -> inferred", () => {
    const b = parseBuilding({ building: "church" }).buildings[0];
    expect(b?.roofHeight).toBe(15);
    expect(b?.heightQuality).toBe("inferred");
  });

  it("unknown type -> default constant", () => {
    const b = parseBuilding({ building: "yes" }).buildings[0];
    expect(b?.roofHeight).toBe(8);
    expect(b?.heightQuality).toBe("default");
  });

  it("never claims surveyed, even when the mapper tagged source=survey", () => {
    const b = parseBuilding({ building: "yes", height: "12", source: "survey" }).buildings[0];
    expect(b?.heightQuality).toBe("explicit");
  });

  it("min_height and building:min_level set the base height", () => {
    expect(parseBuilding({ building: "yes", height: "20", min_height: "6" }).buildings[0]?.baseHeight).toBe(6);
    const levels = parseBuilding({
      building: "yes",
      "building:levels": "5",
      "building:min_level": "2",
    }).buildings[0];
    expect(levels?.baseHeight).toBe(6);
    expect(levels?.roofHeight).toBe(15);
  });

  it("rejects a nonsense height instead of falling through to a guess", () => {
    const r = parseBuilding({ building: "house", height: "about 12" });
    expect(r.buildings).toHaveLength(0);
    expect(r.failures[0]).toMatchObject({ kind: "malformed-input", source: "way/10" });
    expect(r.failures[0]?.detail).toContain("about 12");
  });

  it("rejects a roof at or below its base", () => {
    const r = parseBuilding({ building: "yes", height: "5", min_height: "9" });
    expect(r.buildings).toHaveLength(0);
    expect(r.failures).toHaveLength(1);
  });
});

describe("geometry", () => {
  it("closes an unclosed building way", () => {
    const r = parseOverpassJson({
      elements: [...squareNodes, way(10, [1, 2, 3, 4], { building: "yes" })],
    });
    expect(r.ok && r.value.buildings[0]?.footprint.coordinates[0]).toHaveLength(5);
  });

  it("builds a multipolygon with a hole from unclosed members", () => {
    const elements = [
      node(1, 0, 0),
      node(2, 0.01, 0),
      node(3, 0.01, 0.01),
      node(4, 0, 0.01),
      node(5, 0.002, 0.002),
      node(6, 0.004, 0.002),
      node(7, 0.004, 0.004),
      node(8, 0.002, 0.004),
      way(11, [1, 2, 3]),
      way(12, [3, 4, 1]),
      way(13, [5, 6, 7, 8, 5]),
      relation(
        20,
        [
          { type: "way", ref: 11, role: "outer" },
          { type: "way", ref: 12, role: "outer" },
          { type: "way", ref: 13, role: "inner" },
        ],
        { type: "multipolygon", building: "yes", height: "15" },
      ),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.failures).toEqual([]);
    expect(r.value.buildings).toHaveLength(1);
    const fp = r.value.buildings[0]?.footprint;
    expect(fp?.type).toBe("Polygon");
    expect(fp?.coordinates).toHaveLength(2); // outer + hole
    expect(fp?.coordinates[0]).toHaveLength(5);
    expect(r.value.buildings[0]?.roofHeight).toBe(15);
  });

  it("reverses a member way that runs against the ring direction", () => {
    const elements = [
      node(1, 0, 0),
      node(2, 0.01, 0),
      node(3, 0.01, 0.01),
      node(4, 0, 0.01),
      way(11, [1, 2, 3]),
      way(12, [1, 4, 3]), // reversed relative to the ring
      relation(
        20,
        [
          { type: "way", ref: 11, role: "outer" },
          { type: "way", ref: 12, role: "outer" },
        ],
        { type: "multipolygon", building: "yes" },
      ),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok && r.value.failures).toEqual([]);
    expect(r.ok && r.value.buildings[0]?.footprint.coordinates[0]).toEqual([
      [0, 0],
      [0.01, 0],
      [0.01, 0.01],
      [0, 0.01],
      [0, 0],
    ]);
  });

  it("takes a duplicated member way once instead of doubling the geometry", () => {
    const elements = [
      ...squareNodes,
      way(10, [1, 2, 3, 4, 1]),
      relation(
        20,
        [
          { type: "way", ref: 10, role: "outer" },
          { type: "way", ref: 10, role: "outer" },
        ],
        { type: "multipolygon", building: "yes" },
      ),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok && r.value.failures).toEqual([]);
    const fp = r.ok ? r.value.buildings[0]?.footprint : undefined;
    expect(fp?.type).toBe("Polygon");
    expect(fp?.coordinates).toHaveLength(1);
  });

  it("fails a relation listing one way as both outer and inner", () => {
    const elements = [
      ...squareNodes,
      way(101, [1, 2, 3, 4, 1]),
      relation(
        20,
        [
          { type: "way", ref: 101, role: "outer" },
          { type: "way", ref: 101, role: "inner" },
        ],
        { type: "multipolygon", building: "yes" },
      ),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok && r.value.buildings).toHaveLength(0);
    expect(r.ok && r.value.failures[0]?.detail).toContain("both outer and inner");
  });

  it("does not emit member ways twice", () => {
    const elements = [
      ...squareNodes,
      way(10, [1, 2, 3, 4, 1], { building: "yes" }),
      relation(20, [{ type: "way", ref: 10, role: "outer" }], {
        type: "multipolygon",
        building: "yes",
      }),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok && r.value.buildings).toHaveLength(1);
    expect(r.ok && r.value.buildings[0]?.id).toBe("relation/20");
  });

  it("fails one feature, not the batch, when a node is missing", () => {
    const elements = [
      ...squareNodes,
      way(10, [1, 2, 3, 4, 1], { building: "yes", height: "9" }),
      way(11, [1, 2, 99, 1], { building: "yes" }),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.buildings.map((b) => b.id)).toEqual(["way/10"]);
    expect(r.value.failures[0]?.detail).toContain("missing node 99");
  });

  it("fails a relation whose member node is missing, without fabricating a ring", () => {
    const elements = [
      node(1, 0, 0),
      node(2, 0.01, 0),
      node(3, 0.01, 0.01),
      way(11, [1, 2, 3, 77, 1]),
      relation(20, [{ type: "way", ref: 11, role: "outer" }], {
        type: "multipolygon",
        building: "yes",
      }),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok && r.value.buildings).toHaveLength(0);
    expect(r.ok && r.value.failures[0]?.detail).toContain("missing node 77");
  });

  it("fails a self-referencing / nested relation", () => {
    const elements = [
      relation(20, [{ type: "relation", ref: 20, role: "outer" }], {
        type: "multipolygon",
        building: "yes",
      }),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok && r.value.buildings).toHaveLength(0);
    expect(r.ok && r.value.failures[0]?.detail).toContain("nested relations unsupported");
  });

  it("fails a multipolygon whose rings do not close", () => {
    const elements = [
      node(1, 0, 0),
      node(2, 0.01, 0),
      node(3, 0.01, 0.01),
      way(11, [1, 2, 3]),
      relation(20, [{ type: "way", ref: 11, role: "outer" }], {
        type: "multipolygon",
        building: "yes",
      }),
    ];
    const r = parseOverpassJson({ elements });
    expect(r.ok && r.value.failures[0]?.detail).toContain("does not close");
  });

  it("rejects a response that is not an Overpass result", () => {
    expect(parseOverpassJson({ foo: 1 }).ok).toBe(false);
    expect(parseOverpassJson(null).ok).toBe(false);
  });

  it("reports unusable elements individually", () => {
    const r = parseOverpassJson({ elements: [{ type: "way", id: 1 }] });
    expect(r.ok && r.value.failures[0]).toMatchObject({ source: "elements[0]" });
  });
});

describe("vegetation", () => {
  it("gives a mapped tree an approximate circular crown", () => {
    const r = parseOverpassJson({ elements: [node(1, 10, 50, { natural: "tree" })] });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    const t = r.value.vegetation[0];
    expect(t?.geometry.type).toBe("Polygon");
    expect(t?.topHeight).toBe(10);
    expect(t?.baseHeight).toBe(0);
    expect(t?.transmission.direct).toBe(0.05);
    expect(t?.source).toEqual({ provider: "osm", sourceId: "node/1" });
  });

  it("uses diameter_crown when tagged and rejects nonsense", () => {
    const wide = parseOverpassJson({
      elements: [node(1, 0, 0, { natural: "tree", diameter_crown: "20 m", height: "18" })],
    });
    const narrow = parseOverpassJson({ elements: [node(1, 0, 0, { natural: "tree" })] });
    if (!wide.ok || !narrow.ok) throw new Error("parse failed");
    const spread = (v: typeof wide.value.vegetation) =>
      Math.abs((v[0]?.geometry.coordinates as number[][][])[0]?.[0]?.[0] ?? 0);
    expect(spread(wide.value.vegetation)).toBeGreaterThan(spread(narrow.value.vegetation));

    const bad = parseOverpassJson({
      elements: [node(1, 0, 0, { natural: "tree", diameter_crown: "wide" })],
    });
    expect(bad.ok && bad.value.vegetation).toHaveLength(0);
    expect(bad.ok && bad.value.failures[0]?.detail).toContain("diameter_crown");
  });

  it("models tree_row and hedge as centrelines", () => {
    const elements = [
      ...squareNodes,
      way(10, [1, 2, 3], { natural: "tree_row" }),
      way(11, [1, 4], { barrier: "hedge" }),
    ];
    const r = parseOverpassJson({ elements });
    if (!r.ok) throw new Error("parse failed");
    expect(r.value.vegetation.map((v) => v.geometry.type)).toEqual(["LineString", "LineString"]);
    expect(r.value.vegetation[0]?.topHeight).toBe(10);
    expect(r.value.vegetation[1]?.topHeight).toBe(1.5);
    expect(r.value.vegetation[1]?.transmission.direct).toBe(0.1);
  });

  it("maps wood/forest areas and needleleaved transmission and phenology", () => {
    const r = parseOverpassJson({
      elements: [
        ...squareNodes,
        squareWay({ natural: "wood", leaf_type: "needleleaved", height: "22" }),
      ],
    });
    if (!r.ok) throw new Error("parse failed");
    const w = r.value.vegetation[0];
    expect(w?.geometry.type).toBe("Polygon");
    expect(w?.topHeight).toBe(22);
    expect(w?.transmission.direct).toBe(0.03);
    expect(w?.phenology).toBeUndefined();

    const deciduous = parseOverpassJson({
      elements: [...squareNodes, squareWay({ landuse: "forest", leaf_cycle: "deciduous" })],
    });
    expect(deciduous.ok && deciduous.value.vegetation[0]?.phenology).toEqual({
      leafOnStart: 121,
      leafOnEnd: 305,
    });
  });

  it("rejects a nonsense vegetation height", () => {
    const r = parseOverpassJson({
      elements: [node(1, 0, 0, { natural: "tree", height: "tall" })],
    });
    expect(r.ok && r.value.vegetation).toHaveLength(0);
    expect(r.ok && r.value.failures[0]?.detail).toContain("tall");
  });
});
