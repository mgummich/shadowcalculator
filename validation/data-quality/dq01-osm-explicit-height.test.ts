/**
 * DQ-01 — OSM building with an explicit `height` tag.
 *
 * When OSM states `height` directly, `provider-osm` must emit method
 * `explicit-tag` at quality level `explicit` (per `HEIGHT_METHOD_LEVEL` in
 * `packages/data-model/src/quality.ts`), and NOT touch the fallback
 * machinery at all: no `default-height`/`missing-height` issue, no
 * assumption text. This pins the top of the method-rank ladder documented in
 * `docs/DATA_MODEL.md` ("Height: method and quality").
 */
import { describe, expect, it } from "vitest";
import { parseOverpassCandidates } from "@opensun/provider-osm";
import { conflateBuildings } from "@opensun/analysis";
import { ORIGIN, overpassBody, squareWay } from "./helpers.js";

describe("DQ-01 — OSM explicit height tag", () => {
  const { nodes, way: buildingWay } = squareWay(1, { building: "yes", height: "12" });
  const raw = JSON.parse(overpassBody([...nodes, buildingWay]));

  it("candidate: explicit-tag, level explicit, no default/missing issue", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    expect(parsed.value.candidates).toHaveLength(1);
    const c = parsed.value.candidates[0]!;
    expect(c.height).toBeDefined();
    expect(c.height!.value).toBe(12); // stated directly, no derivation
    expect(c.height!.method).toBe("explicit-tag");
    expect(c.height!.quality.level).toBe("explicit");
    expect(c.height!.quality.issues).toEqual([]);
    expect(c.height!.quality.sources).toEqual([{ provider: "osm", sourceId: "way/1" }]);
  });

  it("selected building: same method/level survive conflation unchanged, provenance and no conflicts", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const r = conflateBuildings(ORIGIN, parsed.value.candidates);
    expect(r.buildings).toHaveLength(1);
    const b = r.buildings[0]!;
    // Expected selected result.
    expect(b.roofHeight).toBe(12);
    expect(b.heightMethod).toBe("explicit-tag");
    // Expected quality.
    expect(b.quality!.height.level).toBe("explicit");
    expect(b.quality!.height.issues).toEqual([]);
    // Expected provenance.
    expect(b.mergedFrom).toEqual([{ provider: "osm", sourceId: "way/1" }]);
    expect(b.source.provider).toBe("osm");
    // Expected limitations/conflicts: none.
    expect(b.conflicts).toBeUndefined();
  });
});
