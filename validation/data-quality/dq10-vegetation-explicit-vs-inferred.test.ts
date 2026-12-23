/**
 * DQ-10 — vegetation: explicit tree vs bare `natural=tree`.
 *
 * `packages/provider-osm/src/vegetation.ts` tracks geometry, height and
 * transmission as three INDEPENDENT `DataQualityResult`s. A tree with
 * `height`/`diameter_crown`/`leaf_type` stated earns better geometry and
 * height quality than a bare `natural=tree` node — but nothing in OSM ever
 * states canopy transmissivity, so `transmission` is capped at `inferred`
 * with issue `approximate-transmission` on BOTH, regardless of how much else
 * is known. That asymmetry (two dimensions improve, one never can) is the
 * exact point `docs/DATA_MODEL.md` "Vegetation" documents.
 */
import { describe, expect, it } from "vitest";
import { parseOverpassCandidates } from "@opensun/provider-osm";
import { node, overpassBody } from "./helpers.js";

describe("DQ-10 — vegetation quality: geometry/height improve, transmission never does", () => {
  const explicitTree = node(100, 0, 0, {
    natural: "tree",
    height: "12",
    diameter_crown: "8", // radius 4 m
    leaf_type: "broadleaved",
  });
  const bareTree = node(101, 0.0005, 0.0005, { natural: "tree" });
  const raw = JSON.parse(overpassBody([explicitTree, bareTree]));

  it("parses both as vegetation obstacles", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    expect(parsed.value.vegetation).toHaveLength(2);
  });

  it("explicit tree: geometry from the tag, height explicit, crown/leafType recorded", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const v = parsed.value.vegetation.find((x) => x.id === "node/100")!;
    // Expected selected result.
    expect(v.topHeight).toBe(12);
    expect(v.crownDiameterMetres).toBe(8);
    expect(v.leafType).toBe("broadleaved");
    // Expected quality: geometry derived-from-tag, height explicit, no default issue.
    expect(v.quality!.geometry.level).toBe("derived");
    expect(v.quality!.geometry.assumptions[0]).toContain("4 m");
    expect(v.quality!.geometry.assumptions[0]).toContain("from diameter_crown");
    expect(v.quality!.height.level).toBe("explicit");
    expect(v.quality!.height.issues).toEqual([]);
  });

  it("bare tree: default geometry radius and default height, with the missing-data issue", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const v = parsed.value.vegetation.find((x) => x.id === "node/101")!;
    // Expected selected result: OSM's own default constants.
    expect(v.topHeight).toBe(10); // VEG_DEFAULTS.tree.height
    expect(v.crownDiameterMetres).toBeUndefined();
    expect(v.leafType).toBe("unknown");
    // Expected quality/limitation: nothing stated, so it says so.
    expect(v.quality!.geometry.level).toBe("derived");
    expect(v.quality!.geometry.assumptions[0]).toContain("3 m"); // DEFAULT_CROWN_RADIUS_M
    expect(v.quality!.geometry.assumptions[0]).toContain("default; no diameter_crown tag");
    expect(v.quality!.height.level).toBe("default");
    expect(v.quality!.height.issues).toContain("incomplete-vegetation");
  });

  it("transmission is approximate-transmission / inferred on BOTH, however much else is known", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    for (const v of parsed.value.vegetation) {
      expect(v.quality!.transmission.level).toBe("inferred");
      expect(v.quality!.transmission.issues).toContain("approximate-transmission");
    }
  });
});
