/**
 * DQ-12 — partial provider outage: Overture fails, OSM succeeds.
 *
 * `loadScene` (`packages/analysis/src/scene-load.ts`) treats each building
 * provider independently: a malformed Overture document degrades to a
 * "failed" source, never takes the whole load down (per `AGENTS.md`
 * "Errors": "provider timeout -> transient error -> orchestration
 * retry/fallback -> degraded UI state", never a silent swallow). The
 * surviving OSM building must come through with its provenance and quality
 * completely untouched by the outage — nothing about the missing Overture
 * data may be invented or blended in.
 */
import { describe, expect, it } from "vitest";
import { DEFAULT_ENDPOINT } from "@opensun/provider-osm";
import { loadScene } from "@opensun/analysis";
import { node, overpassBody, squareWay } from "./helpers.js";

const { nodes, way: buildingWay } = squareWay(120, { building: "yes", height: "9" });
const raw = overpassBody([...nodes, buildingWay]);
const bbox = { south: 0, west: 0, north: 0.002, east: 0.002 };

const fetchImpl: typeof fetch = (async (url: string) => {
  if (url === DEFAULT_ENDPOINT) {
    return new Response(raw, { status: 200, headers: { "Content-Type": "application/json" } });
  }
  throw new Error(`unexpected fetch to ${url}`);
}) as unknown as typeof fetch;

describe("DQ-12 — one provider fails, the other's data is retained untouched", () => {
  it("OSM building present, quality/provenance intact; Overture failure named, nothing fabricated", async () => {
    // Malformed on purpose: not an array and not a GeoJSON FeatureCollection.
    const r = await loadScene({
      bbox,
      fetchImpl,
      overtureBuildings: { not: "a valid overture shape" },
    });
    if (!r.ok) throw new Error(r.failure.detail);

    // Expected selected result: only the surviving provider's building.
    expect(r.value.buildingCount).toBe(1);
    const b = r.value.scene.buildings[0]!;
    expect(b.source.provider).toBe("osm");
    expect(b.mergedFrom).toEqual([{ provider: "osm", sourceId: "way/120" }]);

    // Expected quality: untouched by the outage — still explicit-tag/explicit,
    // no "provider-conflict" or any issue smuggled in from the failure.
    expect(b.heightMethod).toBe("explicit-tag");
    expect(b.quality!.height.level).toBe("explicit");
    expect(b.quality!.height.issues).toEqual([]);
    expect(b.conflicts).toBeUndefined();

    // Expected failure surfaced, naming the failing provider.
    const overtureSource = r.value.sources.find((s) => s.label === "Overture Maps buildings")!;
    expect(overtureSource.status).toBe("failed");
    expect(overtureSource.detail).toBeDefined();
    expect(r.value.failures.some((f) => f.kind === "malformed-input")).toBe(true);

    const osmSource = r.value.sources.find((s) => s.kind === "buildings" && s.label !== "Overture Maps buildings")!;
    expect(osmSource.status).toBe("loaded");

    // Expected: nothing fabricates a confidence for the missing Overture data —
    // heightQuality tally reflects exactly the one real (explicit) building,
    // no phantom counts anywhere else.
    expect(r.value.heightQuality).toEqual({ surveyed: 0, explicit: 1, derived: 0, levels: 0, inferred: 0, default: 0 });
  });
});
