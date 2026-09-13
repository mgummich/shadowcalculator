import { describe, expect, it } from "vitest";
import { DEFAULT_ENDPOINT } from "@opensun/provider-osm";
import { TERRARIUM_SOURCE } from "@opensun/terrain";
import { loadScene, type SceneLoadRequest } from "./scene-load.js";
import { analyzePoint } from "./point-analysis.js";

const node = (id: number, lon: number, lat: number) => ({ type: "node", id, lon, lat });
const way = (id: number, nodes: number[], tags: Record<string, string>) => ({
  type: "way",
  id,
  nodes,
  tags,
});

// Unit-ish square (0,0)-(0.001,0.001) tagged as a 12 m building.
const squareNodes = [node(1, 0, 0), node(2, 0.001, 0), node(3, 0.001, 0.001), node(4, 0, 0.001)];
const buildingWay = way(10, [1, 2, 3, 4, 1], { building: "yes", height: "12" });
const overpassBody = JSON.stringify({ elements: [...squareNodes, buildingWay] });

const bbox = { south: 0, west: 0, north: 0.002, east: 0.002 };

function flatDemImage(): { width: number; height: number; rgba: Uint8ClampedArray } {
  // Terrarium encoding: h = r*256 + g + b/256 - 32768. r=128,g=100,b=0 -> h=100m flat.
  const rgba = new Uint8ClampedArray(TERRARIUM_SOURCE.tileSize * TERRARIUM_SOURCE.tileSize * 4);
  for (let i = 0; i < rgba.length; i += 4) {
    rgba[i] = 128;
    rgba[i + 1] = 100;
    rgba[i + 2] = 0;
    rgba[i + 3] = 255;
  }
  return { width: TERRARIUM_SOURCE.tileSize, height: TERRARIUM_SOURCE.tileSize, rgba };
}

const decodeImage = async (_bytes: ArrayBuffer) => flatDemImage();

type FetchBehavior = {
  overpass?: "ok" | "throw" | "http500";
  dem?: "ok" | "http500";
};

function makeFetch(behavior: FetchBehavior, seen: string[] = []): typeof fetch {
  return (async (url: string, _init?: RequestInit) => {
    seen.push(url);
    if (url === DEFAULT_ENDPOINT) {
      const mode = behavior.overpass ?? "ok";
      if (mode === "throw") throw new TypeError("network down");
      if (mode === "http500") return new Response("boom", { status: 500 });
      return new Response(overpassBody, { status: 200, headers: { "Content-Type": "application/json" } });
    }
    // DEM tile request.
    const mode = behavior.dem ?? "ok";
    if (mode === "http500") return new Response("boom", { status: 500 });
    return new Response(new Uint8Array([0]), { status: 200 });
  }) as unknown as typeof fetch;
}

describe("loadScene happy path", () => {
  it("loads buildings and terrain, tallies heightQuality, reports both sources loaded", async () => {
    const r = await loadScene({ bbox, fetchImpl: makeFetch({}), decodeImage });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(1);
    expect(r.value.vegetationCount).toBe(0);
    expect(r.value.heightQuality).toEqual({ surveyed: 0, explicit: 1, levels: 0, inferred: 0, default: 0 });
    expect(r.value.sources).toHaveLength(2);
    for (const s of r.value.sources) expect(s.status).toBe("loaded");
    expect(r.value.failures).toEqual([]);
    expect(r.value.terrain).toBeDefined();
  });

  // Defect C1 regression: loadScene used to auto-size the terrain march to the
  // bbox half-extent, so a march that "completed" at that distance reported no
  // truncation even though the loaded DEM tile is far smaller than
  // marchTerrainHorizon's real (20 km) default — unknown-beyond-N silently
  // read as clear sky. loadScene must not set maxDistanceMetres at all, so the
  // march runs to the real default and honestly truncates at DEM coverage.
  it("does not auto-size maxDistanceMetres: analyzePoint sees an honest truncation limitation", async () => {
    // A wider bbox than the happy-path one: enough z14 tiles get loaded that
    // the observer at the centre has full bilinear-sample coverage (a tile on
    // every side), while the loaded grid (a few km) is still far short of
    // marchTerrainHorizon's 20 km default in every direction.
    const wideBbox = { south: 0, west: 0, north: 0.05, east: 0.05 };
    // No buildings here: the fixture building sits at (0,0), a bbox corner that
    // would itself need a DEM tile outside any bbox this test picks. This test
    // is about the terrain march, not buildings.
    const noBuildingsFetch = (async (url: string) => {
      if (url === DEFAULT_ENDPOINT) {
        return new Response(JSON.stringify({ elements: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(new Uint8Array([0]), { status: 200 });
    }) as unknown as typeof fetch;
    const r = await loadScene({ bbox: wideBbox, fetchImpl: noBuildingsFetch, decodeImage });
    if (!r.ok) throw new Error(r.failure.detail);
    if (r.value.terrain === undefined) throw new Error("expected terrain to load");
    expect(r.value.terrain.maxDistanceMetres).toBeUndefined();

    const a = analyzePoint({
      loaded: r.value,
      lon: 0.025,
      lat: 0.025,
      timestamp: Date.UTC(2024, 2, 20, 12, 0, 0),
    });
    if (!a.ok) throw new Error(a.failure.detail);
    const truncation = a.value.failures.find(
      (f) => f.kind === "data-limitation" && f.detail.includes("truncated at"),
    );
    expect(truncation).toBeDefined();
    expect(truncation?.detail).toContain("of 20000 m requested");
  });
});

describe("loadScene: buildings fail independently of terrain", () => {
  it("network throw: scene still returned, 0 buildings, buildings source failed, terrain still loaded", async () => {
    const r = await loadScene({ bbox, fetchImpl: makeFetch({ overpass: "throw" }), decodeImage });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(0);
    const buildingsSource = r.value.sources.find((s) => s.kind === "buildings");
    expect(buildingsSource?.status).toBe("failed");
    expect(buildingsSource?.detail).toContain("network down");
    const terrainSource = r.value.sources.find((s) => s.kind === "terrain");
    expect(terrainSource?.status).toBe("loaded");
    expect(r.value.terrain).toBeDefined();
    expect(r.value.failures.some((f) => f.kind === "provider-unavailable")).toBe(true);
  });

  it("HTTP 500: scene still returned, 0 buildings, buildings source failed", async () => {
    const r = await loadScene({ bbox, fetchImpl: makeFetch({ overpass: "http500" }), decodeImage });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(0);
    const buildingsSource = r.value.sources.find((s) => s.kind === "buildings");
    expect(buildingsSource?.status).toBe("failed");
    expect(buildingsSource?.detail).toContain("500");
  });
});

describe("loadScene: terrain fails independently of buildings", () => {
  it("DEM HTTP 500: buildings still loaded, terrain undefined, flat-datum limitation surfaces later", async () => {
    const r = await loadScene({ bbox, fetchImpl: makeFetch({ dem: "http500" }), decodeImage });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(1);
    expect(r.value.terrain).toBeUndefined();
    const terrainSource = r.value.sources.find((s) => s.kind === "terrain");
    expect(terrainSource?.status).toBe("failed");
    expect(r.value.failures.some((f) => f.kind === "provider-unavailable")).toBe(true);

    const point = analyzePoint({
      loaded: r.value,
      lon: 0.0005,
      lat: 0.0005,
      timestamp: Date.UTC(2024, 5, 15, 12, 0, 0),
    });
    if (!point.ok) throw new Error(point.failure.detail);
    expect(
      point.value.failures.some(
        (f) => f.kind === "data-limitation" && f.detail.includes("no DEM supplied"),
      ),
    ).toBe(true);
  });
});

describe("loadScene: decodeImage omitted", () => {
  it("terrain source is absent, no fetch attempted for the DEM", async () => {
    const seen: string[] = [];
    const r = await loadScene({ bbox, fetchImpl: makeFetch({}, seen) });
    if (!r.ok) throw new Error(r.failure.detail);
    const terrainSource = r.value.sources.find((s) => s.kind === "terrain");
    expect(terrainSource?.status).toBe("absent");
    expect(r.value.terrain).toBeUndefined();
    expect(seen.every((u) => u === DEFAULT_ENDPOINT)).toBe(true);
  });
});

describe("loadScene: malformed input", () => {
  it("bad bbox -> err malformed-input", async () => {
    const r = await loadScene({
      bbox: { south: 10, west: 0, north: 5, east: 1 },
      fetchImpl: makeFetch({}),
      decodeImage,
    } satisfies SceneLoadRequest);
    expect(r.ok).toBe(false);
    expect(!r.ok && r.failure.kind).toBe("malformed-input");
  });
});
