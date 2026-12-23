import { describe, expect, it } from "vitest";
import type { BuildingCandidate, DataQualityResult, HeightMethod, HeightResult } from "@opensun/data-model";
import { HEIGHT_METHOD_LEVEL } from "@opensun/data-model";
import { conflateBuildings } from "./conflate.js";

const ORIGIN = { lon: 11.576, lat: 48.137 };
const M_PER_DEG_LAT = 111_320;
const M_PER_DEG_LON = M_PER_DEG_LAT * Math.cos((ORIGIN.lat * Math.PI) / 180);

/** Axis-aligned rectangle in metres relative to ORIGIN, as a closed GeoJSON ring. */
function rect(e0: number, n0: number, e1: number, n1: number) {
  const lon = (e: number) => ORIGIN.lon + e / M_PER_DEG_LON;
  const lat = (n: number) => ORIGIN.lat + n / M_PER_DEG_LAT;
  return {
    type: "Polygon" as const,
    coordinates: [
      [
        [lon(e0), lat(n0)],
        [lon(e1), lat(n0)],
        [lon(e1), lat(n1)],
        [lon(e0), lat(n1)],
        [lon(e0), lat(n0)],
      ],
    ],
  };
}

const quality = (level: DataQualityResult["level"], provider: string, sourceId: string): DataQualityResult => ({
  level,
  issues: [],
  sources: [{ provider, sourceId }],
  assumptions: [],
});

const height = (value: number, method: HeightMethod, provider: string, sourceId: string): HeightResult => ({
  value,
  method,
  quality: quality(HEIGHT_METHOD_LEVEL[method], provider, sourceId),
});

function candidate(
  provider: string,
  sourceId: string,
  footprint: ReturnType<typeof rect>,
  opts: Partial<BuildingCandidate> = {},
): BuildingCandidate {
  return {
    candidateId: `${provider}:${sourceId}`,
    footprint,
    footprintQuality: quality("explicit", provider, sourceId),
    baseHeight: 0,
    source: { provider, sourceId },
    ...opts,
  };
}

describe("conflateBuildings — deduplication", () => {
  it("merges the same building reported by two providers", () => {
    const a = candidate("osm", "way/1", rect(0, 0, 20, 12), {
      height: height(12, "levels", "osm", "way/1"),
    });
    const b = candidate("overture", "gers-1", rect(0.4, -0.3, 20.2, 12.1), {
      height: height(12.5, "explicit-tag", "overture", "gers-1"),
    });
    const r = conflateBuildings(ORIGIN, [a, b]);
    expect(r.buildings).toHaveLength(1);
    expect(r.metrics.geometryMatches).toBe(1);
    expect(r.metrics.dedupMatches).toBe(1);
    // Explicit beats levels-derived: the Overture height wins on METHOD alone.
    expect(r.buildings[0]!.roofHeight).toBe(12.5);
    expect(r.buildings[0]!.heightMethod).toBe("explicit-tag");
    expect(r.buildings[0]!.mergedFrom).toHaveLength(2);
  });

  it("merges slightly shifted footprints of the same building", () => {
    const a = candidate("osm", "way/2", rect(0, 0, 30, 20));
    const b = candidate("overture", "gers-2", rect(1.2, 0.9, 31.1, 20.8));
    const r = conflateBuildings(ORIGIN, [a, b]);
    expect(r.buildings).toHaveLength(1);
  });

  it("does NOT merge adjacent buildings that share a party wall", () => {
    const left = candidate("osm", "way/3", rect(0, 0, 10, 12));
    const right = candidate("overture", "gers-3", rect(10, 0, 20, 12));
    const r = conflateBuildings(ORIGIN, [left, right]);
    expect(r.buildings).toHaveLength(2);
    expect(r.metrics.dedupMatches).toBe(0);
  });

  it("does NOT merge a heavily overlapping but distinct neighbour below the IoU threshold", () => {
    // 50% overlap: real for two mis-digitised neighbours, below MIN_MERGE_IOU.
    const a = candidate("osm", "way/4", rect(0, 0, 20, 10));
    const b = candidate("overture", "gers-4", rect(10, 0, 30, 10));
    const r = conflateBuildings(ORIGIN, [a, b]);
    expect(r.buildings).toHaveLength(2);
  });

  it("never merges two candidates from the same provider, however much they overlap", () => {
    const a = candidate("osm", "way/5", rect(0, 0, 20, 12));
    const b = candidate("osm", "way/6", rect(0, 0, 20, 12));
    const r = conflateBuildings(ORIGIN, [a, b]);
    expect(r.buildings).toHaveLength(2);
  });

  it("keeps a building part separate from the whole it sits inside", () => {
    const whole = candidate("osm", "way/7", rect(0, 0, 30, 20));
    const part = candidate("cityjson", "B1-part", rect(1, 1, 29, 19), {
      isPart: true,
      height: height(25, "authoritative-lod", "cityjson", "B1-part"),
    });
    const r = conflateBuildings(ORIGIN, [whole, part]);
    expect(r.buildings).toHaveLength(2);
  });

  it("merges by cross-reference id even when the geometry disagrees", () => {
    const osm = candidate("osm", "way/8", rect(0, 0, 20, 12));
    const overture = candidate("overture", "gers-8", rect(40, 40, 62, 53), {
      crossRefs: [{ provider: "osm", sourceId: "way/8" }],
      height: height(30, "explicit-tag", "overture", "gers-8"),
    });
    const r = conflateBuildings(ORIGIN, [osm, overture]);
    expect(r.buildings).toHaveLength(1);
    expect(r.metrics.crossReferenceMatches).toBe(1);
    expect(r.groups[0]!.matchedBy).toBe("cross-reference");
    // The geometries disagree, so that disagreement is recorded, not hidden.
    expect(r.buildings[0]!.conflicts?.some((c) => c.field === "footprint")).toBe(true);
  });

  it("merges a multipart structure with the provider that mapped only its main block", () => {
    // Overture has the block (20x12 = 240 m2) AND an annex (10x8 = 80 m2) in one
    // MultiPolygon; OSM has the block only. IoU = 240/320 = 0.75, above the
    // threshold, so they are the same building and the RICHER footprint wins.
    const multi: BuildingCandidate = {
      ...candidate("overture", "gers-9", rect(0, 0, 20, 12)),
      footprint: {
        type: "MultiPolygon",
        coordinates: [rect(0, 0, 20, 12).coordinates, rect(40, 0, 50, 8).coordinates],
      },
    };
    const osm = candidate("osm", "way/9", rect(0, 0, 20, 12));
    const r = conflateBuildings(ORIGIN, [multi, osm]);
    expect(r.buildings).toHaveLength(1);
    expect(r.buildings[0]!.footprint.type).toBe("MultiPolygon");
    expect(r.buildings[0]!.mergedFrom).toHaveLength(2);
  });

  it("does not swallow a separately mapped annex into the multipart it belongs beside", () => {
    // Same multipart, but OSM also maps the annex on its own. IoU(multi, annex)
    // = 80/320 = 0.25, below the threshold, so the annex survives as its own
    // obstacle instead of vanishing into the complex.
    const multi: BuildingCandidate = {
      ...candidate("overture", "gers-9b", rect(0, 0, 20, 12)),
      footprint: {
        type: "MultiPolygon",
        coordinates: [rect(0, 0, 20, 12).coordinates, rect(40, 0, 50, 8).coordinates],
      },
    };
    const annex = candidate("osm", "way/9b", rect(40, 0, 50, 8));
    const r = conflateBuildings(ORIGIN, [multi, annex]);
    expect(r.buildings).toHaveLength(2);
  });

  it("is order-independent and deterministic", () => {
    const a = candidate("osm", "way/10", rect(0, 0, 20, 12), { height: height(9, "levels", "osm", "way/10") });
    const b = candidate("overture", "gers-10", rect(0.2, 0.2, 20.1, 12.2), {
      height: height(9.4, "explicit-tag", "overture", "gers-10"),
    });
    const c = candidate("osm", "way/11", rect(100, 100, 120, 112));
    const forward = conflateBuildings(ORIGIN, [a, b, c]);
    const backward = conflateBuildings(ORIGIN, [c, b, a]);
    expect(JSON.stringify(backward)).toBe(JSON.stringify(forward));
  });
});

describe("conflateBuildings — field selection", () => {
  it("applies the fallback height exactly once, when no provider knows one", () => {
    const r = conflateBuildings(ORIGIN, [candidate("osm", "way/20", rect(0, 0, 10, 10))]);
    const b = r.buildings[0]!;
    expect(b.roofHeight).toBe(8);
    expect(b.heightMethod).toBe("fallback-constant");
    expect(b.heightQuality).toBe("default");
    expect(b.quality!.height.level).toBe("default");
    expect(b.quality!.height.issues).toContain("default-height");
    expect(b.quality!.height.assumptions[0]).toContain("8 m default");
  });

  it("honours a configured fallback height", () => {
    const r = conflateBuildings(ORIGIN, [candidate("osm", "way/21", rect(0, 0, 10, 10))], {
      defaultBuildingHeightMetres: 6.5,
    });
    expect(r.buildings[0]!.roofHeight).toBe(6.5);
  });

  it("prefers an authoritative LoD height over an explicit tag", () => {
    const lod = candidate("cityjson", "B2", rect(0, 0, 20, 12), {
      height: height(18.2, "authoritative-lod", "cityjson", "B2"),
    });
    const osm = candidate("osm", "way/22", rect(0.3, 0.2, 20.2, 12.1), {
      height: height(15, "explicit-tag", "osm", "way/22"),
    });
    const r = conflateBuildings(ORIGIN, [lod, osm]);
    expect(r.buildings[0]!.roofHeight).toBe(18.2);
    expect(r.buildings[0]!.heightQuality).toBe("surveyed");
  });

  it("records a height conflict instead of averaging, and marks the quality", () => {
    const a = candidate("osm", "way/23", rect(0, 0, 20, 12), {
      height: height(12, "explicit-tag", "osm", "way/23"),
    });
    const b = candidate("overture", "gers-23", rect(0.2, 0.1, 20.1, 12.1), {
      height: height(30, "explicit-tag", "overture", "gers-23"),
    });
    const r = conflateBuildings(ORIGIN, [a, b]);
    const built = r.buildings[0]!;
    // Both state explicit-tag, so the documented tie-break decides: provider
    // trust order puts overture ahead of osm. Never an average of 12 and 30.
    expect(built.roofHeight).toBe(30);
    expect(built.source.provider).toBe("overture");
    const conflict = built.conflicts!.find((c) => c.field === "height")!;
    expect(conflict.alternatives).toHaveLength(1);
    expect(conflict.reason).toContain("NOT averaged");
    expect(built.quality!.height.issues).toContain("provider-conflict");
  });

  it("does not record a conflict for heights that agree within tolerance", () => {
    const a = candidate("osm", "way/24", rect(0, 0, 20, 12), {
      height: height(12, "explicit-tag", "osm", "way/24"),
    });
    const b = candidate("overture", "gers-24", rect(0.2, 0.1, 20.1, 12.1), {
      height: height(13, "explicit-tag", "overture", "gers-24"),
    });
    const r = conflateBuildings(ORIGIN, [a, b]);
    expect(r.buildings[0]!.conflicts).toBeUndefined();
  });

  it("breaks an exact method tie by provider trust, deterministically", () => {
    const osm = candidate("osm", "way/25", rect(0, 0, 20, 12), {
      height: height(12, "explicit-tag", "osm", "way/25"),
    });
    const overture = candidate("overture", "gers-25", rect(0.2, 0.1, 20.1, 12.1), {
      height: height(40, "explicit-tag", "overture", "gers-25"),
    });
    const r = conflateBuildings(ORIGIN, [osm, overture], { providerTrust: ["osm", "overture"] });
    expect(r.buildings[0]!.roofHeight).toBe(12);
    const flipped = conflateBuildings(ORIGIN, [osm, overture], { providerTrust: ["overture", "osm"] });
    expect(flipped.buildings[0]!.roofHeight).toBe(40);
  });

  it("prefers a footprint of better stated quality", () => {
    const survey = candidate("cityjson", "B3", rect(0, 0, 20, 12), {
      footprintQuality: quality("authoritative", "cityjson", "B3"),
    });
    const osm = candidate("osm", "way/26", rect(0.4, 0.3, 20.3, 12.2));
    const r = conflateBuildings(ORIGIN, [survey, osm]);
    expect(r.buildings[0]!.id).toBe("cityjson:B3");
    expect(r.buildings[0]!.quality!.footprint.level).toBe("authoritative");
  });

  it("prefers a known roof shape over an unknown one and keeps both sources", () => {
    const a = candidate("osm", "way/27", rect(0, 0, 20, 12), {
      roof: { shape: "unknown", quality: quality("unknown", "osm", "way/27") },
    });
    const b = candidate("overture", "gers-27", rect(0.2, 0.1, 20.1, 12.1), {
      roof: { shape: "gabled", ridgeHeight: 14, quality: quality("explicit", "overture", "gers-27") },
    });
    const r = conflateBuildings(ORIGIN, [a, b]);
    expect(r.buildings[0]!.roof!.shape).toBe("gabled");
    expect(r.buildings[0]!.quality!.roof!.level).toBe("explicit");
  });

  it("reports metrics by height method", () => {
    const r = conflateBuildings(ORIGIN, [
      candidate("osm", "way/30", rect(0, 0, 10, 10), { height: height(9, "explicit-tag", "osm", "way/30") }),
      candidate("osm", "way/31", rect(50, 0, 60, 10), { height: height(9, "levels", "osm", "way/31") }),
      candidate("osm", "way/32", rect(100, 0, 110, 10)),
    ]);
    expect(r.metrics.candidateCount).toBe(3);
    expect(r.metrics.buildingCount).toBe(3);
    expect(r.metrics.heightByMethod["explicit-tag"]).toBe(1);
    expect(r.metrics.heightByMethod.levels).toBe(1);
    expect(r.metrics.heightByMethod["fallback-constant"]).toBe(1);
  });
});
