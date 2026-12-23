/**
 * DQ-03 — OSM building with no height information at all.
 *
 * `provider-osm` never applies the fallback constant itself (see
 * `packages/provider-osm/src/height.ts` `resolveBuildingHeight` doc comment):
 * the candidate must come out of the parser with `height === undefined`. The
 * blanket default is applied exactly ONCE, by `conflateBuildings` at
 * selection time (`packages/analysis/src/conflate.ts` `fallbackHeight`), so a
 * provider's own guess never competes against another provider's
 * measurement. This fixture pins both halves of that contract.
 */
import { describe, expect, it } from "vitest";
import { parseOverpassCandidates } from "@opensun/provider-osm";
import { conflateBuildings } from "@opensun/analysis";
import { ORIGIN, overpassBody, squareWay } from "./helpers.js";

describe("DQ-03 — no height info: fallback applied once, at selection", () => {
  // Bare building=yes: no height, no building:levels, and "yes" is not in the
  // building-type table, so no type-inference either.
  const { nodes, way: buildingWay } = squareWay(3, { building: "yes" });
  const raw = JSON.parse(overpassBody([...nodes, buildingWay]));

  it("candidate itself carries no height at all", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const c = parsed.value.candidates[0]!;
    expect(c.height).toBeUndefined();
  });

  it("selection applies the fallback exactly once: fallback-constant, default, issue, provenance", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const r = conflateBuildings(ORIGIN, parsed.value.candidates);
    expect(r.buildings).toHaveLength(1);
    const b = r.buildings[0]!;
    // Expected selected result: the DEFAULT_BUILDING_HEIGHT_M constant in conflate.ts.
    expect(b.roofHeight).toBe(8);
    expect(b.heightMethod).toBe("fallback-constant");
    // Expected quality.
    expect(b.heightQuality).toBe("default");
    expect(b.quality!.height.level).toBe("default");
    expect(b.quality!.height.issues).toContain("default-height");
    expect(b.quality!.height.issues).toContain("missing-height");
    expect(b.quality!.height.assumptions[0]).toContain("8 m default");
    // Expected provenance: attributed to the one candidate that fed selection.
    expect(b.mergedFrom).toEqual([{ provider: "osm", sourceId: "way/3" }]);
    // No provider ever raced its own guess: only one candidate existed at all.
    expect(r.metrics.candidateCount).toBe(1);
    expect(b.conflicts).toBeUndefined();
  });
});
