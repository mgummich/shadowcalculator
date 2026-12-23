/**
 * DQ-04 — the same building reported by OSM and Overture.
 *
 * Geometry overlaps enough to merge (`docs/DATA_MODEL.md` "Deduplication
 * policy": IoU >= 0.6, centroid <= 25 m). Selection is per FIELD
 * (`docs/DATA_MODEL.md` "Field-level selection"), not per record: the
 * OSM candidate only knows `building:levels` (method `levels`, rank 2), the
 * Overture candidate states `height` directly (method `explicit-tag`, rank
 * 4). `HEIGHT_METHOD_RANK` must pick the better METHOD, not the "better"
 * provider by trust — trust only breaks exact ties.
 */
import { describe, expect, it } from "vitest";
import { conflateBuildings } from "@opensun/analysis";
import { candidate, height, ORIGIN, rect } from "./helpers.js";

describe("DQ-04 — cross-provider merge, better method wins the height", () => {
  const osm = candidate("osm", "way/40", rect(0, 0, 20, 12), {
    height: height(9, "levels", "osm", "way/40"), // 3 levels x 3.0 m assumed
  });
  // 9.5 m, within the height-agreement tolerance of the OSM 9 m (max(2 m, 15%)),
  // so this fixture isolates the METHOD comparison from a value conflict —
  // DQ-06 pins the conflict case separately.
  const overture = candidate("overture", "ov-40", rect(0.3, 0.2, 20.2, 12.1), {
    height: height(9.5, "explicit-tag", "overture", "ov-40"), // stated directly
  });

  it("one building out, explicit-tag wins over levels, mergedFrom lists both", () => {
    const r = conflateBuildings(ORIGIN, [osm, overture]);
    expect(r.buildings).toHaveLength(1);
    const b = r.buildings[0]!;
    // Expected selected result.
    expect(b.roofHeight).toBe(9.5);
    expect(b.heightMethod).toBe("explicit-tag");
    // Expected quality.
    expect(b.quality!.height.level).toBe("explicit");
    // Expected provenance.
    expect(b.mergedFrom).toEqual([
      { provider: "osm", sourceId: "way/40" },
      { provider: "overture", sourceId: "ov-40" },
    ]);
    // Expected limitations/conflicts: footprints and heights both agree within
    // tolerance here, so none.
    expect(b.conflicts).toBeUndefined();
  });

  it("is deterministic regardless of input order", () => {
    const forward = conflateBuildings(ORIGIN, [osm, overture]);
    const backward = conflateBuildings(ORIGIN, [overture, osm]);
    expect(JSON.stringify(backward)).toBe(JSON.stringify(forward));
  });
});
