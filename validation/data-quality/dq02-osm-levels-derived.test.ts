/**
 * DQ-02 — OSM `building:levels` derived height.
 *
 * No `height` tag, only `building:levels=4`. `resolveStatedTop`
 * (`packages/provider-osm/src/height.ts`) multiplies by the assumed storey
 * height (3.0 m, the OSM wiki's own rule of thumb): 4 levels x 3.0 m = 12 m.
 * Method must be `levels`, quality level `derived` (`HEIGHT_METHOD_LEVEL.levels
 * === "derived"`), and the assumption text must name the storey height so a
 * user can see exactly what was assumed, not just that something was.
 */
import { describe, expect, it } from "vitest";
import { parseOverpassCandidates } from "@opensun/provider-osm";
import { conflateBuildings } from "@opensun/analysis";
import { ORIGIN, overpassBody, squareWay } from "./helpers.js";

describe("DQ-02 — OSM building:levels derived height", () => {
  const LEVELS = 4;
  const FLOOR_M = 3.0;
  const EXPECTED_M = LEVELS * FLOOR_M; // 4 x 3.0 m = 12 m

  const { nodes, way: buildingWay } = squareWay(2, { building: "yes", "building:levels": String(LEVELS) });
  const raw = JSON.parse(overpassBody([...nodes, buildingWay]));

  it("candidate: levels, derived, assumption names the storey height", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const c = parsed.value.candidates[0]!;
    expect(c.height!.value).toBe(EXPECTED_M);
    expect(c.height!.method).toBe("levels");
    expect(c.height!.quality.level).toBe("derived");
    expect(c.height!.quality.assumptions).toEqual([`${FLOOR_M} m per storey (building:levels=${LEVELS})`]);
  });

  it("selected building: value, method, quality and provenance all survive selection", () => {
    const parsed = parseOverpassCandidates(raw);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    const r = conflateBuildings(ORIGIN, parsed.value.candidates);
    const b = r.buildings[0]!;
    expect(b.roofHeight).toBe(EXPECTED_M);
    expect(b.heightMethod).toBe("levels");
    expect(b.quality!.height.level).toBe("derived");
    expect(b.quality!.height.assumptions[0]).toContain("3 m per storey");
    expect(b.mergedFrom).toEqual([{ provider: "osm", sourceId: "way/2" }]);
    expect(b.conflicts).toBeUndefined();
  });
});
