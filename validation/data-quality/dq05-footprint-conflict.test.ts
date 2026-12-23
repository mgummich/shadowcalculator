/**
 * DQ-05 — footprint conflict between two providers.
 *
 * Two providers describe the same building (IoU above the 0.6 MERGE
 * threshold, so they are one real building) but their footprints disagree
 * below the 0.9 FOOTPRINT_AGREEMENT_IOU threshold documented in
 * `docs/DATA_MODEL.md` ("Conflicts"): the disagreement itself is a
 * data-quality fact, so it must be recorded, not hidden by just picking a
 * winner silently.
 *
 * Shift chosen so IoU sits clearly between 0.6 and 0.9 (~0.68), away from
 * both boundaries and from the sampled-IoU error `footprint-overlap.ts`
 * documents (`GRID = 24` over the bounding-box intersection).
 */
import { describe, expect, it } from "vitest";
import { conflateBuildings } from "@opensun/analysis";
import { candidate, ORIGIN, quality, rect } from "./helpers.js";

describe("DQ-05 — footprint conflict: better quality wins, alternative recorded", () => {
  // 20x12 = 240 m2 each. Intersection of [0,20]x[0,12] and [1.5,21.5]x[1.5,13.5]
  // is [1.5,20]x[1.5,12] = 18.5 x 10.5 = 194.25 m2.
  // union = 240 + 240 - 194.25 = 285.75 -> IoU = 194.25 / 285.75 = 0.6797...
  const authoritative = candidate("cityjson", "B5", rect(0, 0, 20, 12), {
    footprintQuality: quality("authoritative", "cityjson", "B5"),
  });
  const explicit = candidate("osm", "way/50", rect(1.5, 1.5, 21.5, 13.5));

  it("keeps the higher-quality footprint and records the alternative as a SourceConflict", () => {
    const r = conflateBuildings(ORIGIN, [authoritative, explicit]);
    expect(r.buildings).toHaveLength(1);
    const b = r.buildings[0]!;
    // Expected selected result: cityjson's footprint/id wins on quality level.
    expect(b.id).toBe("cityjson:B5");
    // Expected quality.
    expect(b.quality!.footprint.level).toBe("authoritative");
    // Expected limitations/conflicts.
    expect(b.conflicts).toBeDefined();
    const conflict = b.conflicts!.find((c) => c.field === "footprint");
    expect(conflict).toBeDefined();
    expect(conflict!.selected).toEqual({ provider: "cityjson", sourceId: "B5" });
    expect(conflict!.alternatives).toHaveLength(1);
    expect(conflict!.alternatives[0]!.source).toEqual({ provider: "osm", sourceId: "way/50" });
    // Expected provenance.
    expect(b.mergedFrom).toEqual([
      { provider: "cityjson", sourceId: "B5" },
      { provider: "osm", sourceId: "way/50" },
    ]);
  });

  it("is deterministic regardless of input order", () => {
    const forward = conflateBuildings(ORIGIN, [authoritative, explicit]);
    const backward = conflateBuildings(ORIGIN, [explicit, authoritative]);
    expect(JSON.stringify(backward)).toBe(JSON.stringify(forward));
  });
});
