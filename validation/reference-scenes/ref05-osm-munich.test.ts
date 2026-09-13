/**
 * REF-05 — real OSM location, provider-osm -> shadow-cpu integration smoke test.
 *
 * A small, hand-written, CHECKED-IN Overpass JSON fixture near Marienplatz,
 * Munich (48.1372 N, 11.5756 E). No network anywhere in this file. Four
 * buildings, one per height-resolution rung documented in
 * packages/provider-osm/src/parse.ts (`resolveBuildingHeight`):
 *   height=...            -> "explicit"
 *   building:levels=...   -> "levels"
 *   building type only    -> "inferred" (apartments = 12 m)
 *   nothing                -> "default" (8 m)
 * "surveyed" is never emitted by the OSM parser, so it is not exercised here.
 */
import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { parseOverpassJson } from "@opensun/provider-osm";
import { pointSunVisibility } from "@opensun/shadow-cpu";

const ORIGIN = { lon: 11.5756, lat: 48.1372 };

// ~0.0001 deg lon/lat near 48.14 N is roughly 7.4 m (lon) x 11.1 m (lat) —
// realistic small-building footprints, not a survey-accurate trace.
const node = (id: number, lon: number, lat: number) => ({ type: "node", id, lon, lat });
const way = (id: number, nodes: number[], tags: Record<string, string>) => ({
  type: "way",
  id,
  nodes,
  tags,
});

/** 4-node closed rectangle, `dLon`/`dLat` degrees wide/tall, south-west corner at (lon, lat). */
function rectangleWay(wayId: number, firstNodeId: number, lon: number, lat: number, tags: Record<string, string>) {
  const dLon = 0.0001;
  const dLat = 0.0001;
  const nodes = [
    node(firstNodeId, lon, lat),
    node(firstNodeId + 1, lon + dLon, lat),
    node(firstNodeId + 2, lon + dLon, lat + dLat),
    node(firstNodeId + 3, lon, lat + dLat),
  ];
  const w = way(
    wayId,
    [firstNodeId, firstNodeId + 1, firstNodeId + 2, firstNodeId + 3, firstNodeId],
    tags,
  );
  return { nodes, way: w };
}

const buildingA = rectangleWay(101, 1001, 11.5750, 48.1370, { building: "yes", height: "12" });
const buildingB = rectangleWay(102, 1011, 11.5756, 48.1370, { building: "yes", "building:levels": "5" });
const buildingC = rectangleWay(103, 1021, 11.5762, 48.1370, { building: "apartments" });
const buildingD = rectangleWay(104, 1031, 11.5756, 48.1376, { building: "yes" });

const fixture = {
  elements: [
    ...buildingA.nodes,
    buildingA.way,
    ...buildingB.nodes,
    buildingB.way,
    ...buildingC.nodes,
    buildingC.way,
    ...buildingD.nodes,
    buildingD.way,
  ],
};

describe("REF-05 OSM Munich fixture -> shadow-cpu", () => {
  const parsed = parseOverpassJson(fixture);
  if (!parsed.ok) throw new Error(parsed.failure.detail);

  it("parses all four buildings with zero OSM-level failures", () => {
    expect(parsed.value.failures).toEqual([]);
    expect(parsed.value.buildings).toHaveLength(4);
  });

  it("heightQuality provenance matches what each building's tags imply", () => {
    const byId = new Map(parsed.value.buildings.map((b) => [b.id, b]));
    expect(byId.get("way/101")?.heightQuality).toBe("explicit");
    expect(byId.get("way/101")?.roofHeight).toBe(12);
    expect(byId.get("way/102")?.heightQuality).toBe("levels");
    expect(byId.get("way/102")?.roofHeight).toBe(15); // 5 levels * default 3 m
    expect(byId.get("way/103")?.heightQuality).toBe("inferred");
    expect(byId.get("way/103")?.roofHeight).toBe(12); // BUILDING_TYPE_HEIGHT_M.apartments
    expect(byId.get("way/104")?.heightQuality).toBe("default");
    expect(byId.get("way/104")?.roofHeight).toBe(8); // DEFAULT_BUILDING_HEIGHT_M
  });

  it("a point query against the parsed scene succeeds with no query-level failures", () => {
    const scene: Scene = { origin: ORIGIN, buildings: parsed.value.buildings, vegetation: [] };
    const observer = { lon: ORIGIN.lon, lat: ORIGIN.lat, heightAboveGround: 0 };
    const sun = { altitudeRad: (40 * Math.PI) / 180, azimuthRad: Math.PI };
    const result = pointSunVisibility(scene, observer, sun);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    // No DEM was supplied, so the one expected limitation is the documented
    // shared-ground-datum note (scene.ts); nothing else should be reported.
    expect(result.value.limitations).toHaveLength(1);
    expect(result.value.limitations[0]?.kind).toBe("data-limitation");
  });
});
