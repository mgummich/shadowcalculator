/**
 * DQ-11 — adjacent buildings sharing a party wall must NOT merge.
 *
 * `docs/DATA_MODEL.md` "Deduplication policy" is explicit about the bias:
 * merging two terraced houses into one silently deletes a real shadow
 * caster (invisible, wrong); failing to merge a duplicate just draws one
 * building twice (visible, harmless). Two footprints sharing only a party
 * wall score IoU ~= 0 (a shared boundary has no area), far below the 0.6
 * MIN_MERGE_IOU threshold, so they must stay two obstacles even though they
 * come from two different providers and touch exactly.
 */
import { describe, expect, it } from "vitest";
import { conflateBuildings } from "@opensun/analysis";
import { candidate, ORIGIN, rect } from "./helpers.js";

describe("DQ-11 — terraced footprints from two providers stay two buildings", () => {
  const left = candidate("osm", "way/110", rect(0, 0, 10, 12));
  const right = candidate("overture", "ov-111", rect(10, 0, 20, 12));

  it("produces two buildings, no dedup match, each keeps its own provenance", () => {
    const r = conflateBuildings(ORIGIN, [left, right]);
    // Expected selected result: two separate obstacles.
    expect(r.buildings).toHaveLength(2);
    expect(r.metrics.dedupMatches).toBe(0);
    expect(r.metrics.geometryMatches).toBe(0);
    // Expected provenance: each building keeps its own single-provider mergedFrom.
    const byId = new Map(r.buildings.map((b) => [b.id, b]));
    expect(byId.get("osm:way/110")!.mergedFrom).toEqual([{ provider: "osm", sourceId: "way/110" }]);
    expect(byId.get("overture:ov-111")!.mergedFrom).toEqual([{ provider: "overture", sourceId: "ov-111" }]);
    // Expected limitations/conflicts: none — there was never a group to disagree within.
    expect(byId.get("osm:way/110")!.conflicts).toBeUndefined();
    expect(byId.get("overture:ov-111")!.conflicts).toBeUndefined();
  });

  it("is deterministic regardless of input order", () => {
    const forward = conflateBuildings(ORIGIN, [left, right]);
    const backward = conflateBuildings(ORIGIN, [right, left]);
    expect(JSON.stringify(backward)).toBe(JSON.stringify(forward));
  });
});
