/**
 * DQ-06 — height conflict between two equally-evidenced heights.
 *
 * Both providers state `height` directly: same method (`explicit-tag`), same
 * rank (4). The values differ by more than `max(2 m, 15%)`
 * (`docs/DATA_MODEL.md` "Conflicts"), so this is NOT resolved by method rank
 * — it falls to the tie-break: provider trust order, then candidate id
 * (`conflate.ts` `bestBy`). Default trust is `["cityjson", "overture",
 * "osm"]`, so overture (rank 1) beats osm (rank 2) here. The value is never
 * averaged, and the disagreement travels WITH the selected number via the
 * `provider-conflict` issue, not in a side channel only.
 */
import { describe, expect, it } from "vitest";
import { conflateBuildings } from "@opensun/analysis";
import { candidate, height, ORIGIN, rect } from "./helpers.js";

describe("DQ-06 — height conflict: deterministic policy, not averaged", () => {
  const osm = candidate("osm", "way/60", rect(0, 0, 20, 12), {
    height: height(12, "explicit-tag", "osm", "way/60"),
  });
  const overture = candidate("overture", "ov-60", rect(0.2, 0.1, 20.1, 12.1), {
    height: height(30, "explicit-tag", "overture", "ov-60"),
  });
  const average = (12 + 30) / 2; // 21 — the value that must NEVER be selected

  it("selects overture's value by default provider trust, not the average", () => {
    const r = conflateBuildings(ORIGIN, [osm, overture]);
    const b = r.buildings[0]!;
    // Expected selected result: overture (trust rank 1) over osm (rank 2).
    expect(b.roofHeight).toBe(30);
    expect(b.roofHeight).not.toBe(average);
    // Expected provenance.
    expect(b.source.provider).toBe("overture");
    // Expected quality: the disagreement travels with the selected value.
    expect(b.quality!.height.issues).toContain("provider-conflict");
    // Expected limitations/conflicts.
    const conflict = b.conflicts!.find((c) => c.field === "height")!;
    expect(conflict).toBeDefined();
    expect(conflict.reason).toContain("NOT averaged");
    expect(conflict.selected).toEqual({ provider: "overture", sourceId: "ov-60" });
    expect(conflict.alternatives).toEqual([
      { source: { provider: "osm", sourceId: "way/60" }, value: "12 m (explicit-tag)" },
    ]);
  });

  it("is deterministic regardless of input order", () => {
    const forward = conflateBuildings(ORIGIN, [osm, overture]);
    const backward = conflateBuildings(ORIGIN, [overture, osm]);
    expect(JSON.stringify(backward)).toBe(JSON.stringify(forward));
  });
});
