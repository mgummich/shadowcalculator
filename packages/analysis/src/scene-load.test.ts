import { describe, expect, it } from "vitest";
import { DEFAULT_ENDPOINT } from "@opensun/provider-osm";
import { TERRARIUM_SOURCE, lonLatToTile, tilePixelToLonLat, type DemSource } from "@opensun/terrain";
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
    expect(r.value.heightQuality).toEqual({ surveyed: 0, explicit: 1, derived: 0, levels: 0, inferred: 0, default: 0 });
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

    // The DEM's own surface caveat must reach the NUMERICAL result, not only the terrain
    // provenance panel: Terrarium is a mosaic whose `model` is "unknown", so an answer
    // derived from it may double-count separately-modelled buildings/canopy.
    expect(r.value.terrainRef?.model).toBe("unknown");
    const caveat = a.value.failures.find(
      (f) => f.kind === "data-limitation" && f.detail.includes("does not state whether it measures bare earth"),
    );
    expect(caveat, "the terrain surface caveat must travel with the analysis result").toBeDefined();
  });
});

describe("loadScene: rejected malformed features are attributed to the PROVIDER", () => {
  it("names the DEM source for a malformed DEM record, not a building provider", async () => {
    // One tile decodes to dimensions inconsistent with its own buffer — a malformed DEM
    // record — while the rest are fine, so the grid still loads and the rejection is
    // counted where it came from.
    let calls = 0;
    const partlyBadDecoder = async (_bytes: ArrayBuffer) => {
      calls++;
      return calls === 1
        ? { width: 256, height: 256, rgba: new Uint8ClampedArray(8) }
        : flatDemImage();
    };
    const wide = { south: 0, west: 0, north: 0.05, east: 0.05 };
    const r = await loadScene({ bbox: wide, fetchImpl: makeFetch({}), decodeImage: partlyBadDecoder });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.terrain).toBeDefined();
    expect(r.value.failures.some((f) => f.kind === "malformed-input")).toBe(true);
    expect(r.value.rejectedByProvider).toEqual({ [TERRARIUM_SOURCE.id]: 1 });
  });

  it("names osm/overture/cityjson, never a feature-id prefix such as 'way' or 'unknown'", async () => {
    // Every provider's `Failure.source` is the offending FEATURE id ("way/10", a
    // GERS id) or absent entirely, so a count derived from it reported "way: 1".
    const body = JSON.stringify({
      elements: [...squareNodes, way(10, [1, 2, 3, 4, 1], { building: "yes", height: "tall" })],
    });
    const fetchImpl = (async (url: string) => {
      if (url === DEFAULT_ENDPOINT)
        return new Response(body, { status: 200, headers: { "Content-Type": "application/json" } });
      return new Response(new Uint8Array([0]), { status: 200 });
    }) as unknown as typeof fetch;
    const r = await loadScene({
      bbox,
      fetchImpl,
      decodeImage,
      overtureBuildings: [42],
      cityJsonDocument: {
        type: "CityJSON",
        version: "1.1",
        CityObjects: { "bad-index": { type: "Building", geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[0, 1, 2, 99]]] }] } },
        vertices: [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0]],
        transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
      },
    });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.rejectedByProvider).toEqual({ osm: 1, overture: 1, cityjson: 1 });
    for (const key of Object.keys(r.value.rejectedByProvider)) {
      expect(["osm", "overture", "cityjson", "unknown"]).toContain(key);
      expect(key).not.toBe("way");
    }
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

// ---------------------------------------------------------------------------
// Phase 2 failure-behaviour matrix. Every case here must: keep valid sources,
// surface the limitation/failure in `sources`/`failures`, retain provenance,
// never throw, never return `err` (that is reserved for a bad bbox this
// module can catch before firing a request), and never fabricate a
// confidence level for missing data. Driven entirely through the injected
// `fetchImpl`/`decodeImage`, as every other test in this file.
// ---------------------------------------------------------------------------
describe("loadScene: Phase 2 failure-behaviour matrix", () => {
  it("Overture unavailable / absent: no overtureBuildings supplied -> no overture source at all, OSM unaffected", async () => {
    const r = await loadScene({ bbox, fetchImpl: makeFetch({}), decodeImage });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(1);
    expect(r.value.sources.some((s) => s.label === "Overture Maps buildings")).toBe(false);
    expect(r.value.failures.every((f) => !(f.kind === "malformed-input" && f.detail.includes("Overture")))).toBe(
      true,
    );
  });

  it("CityJSON malformed: bad document -> failed source, OSM buildings still returned, err never used", async () => {
    const r = await loadScene({
      bbox,
      fetchImpl: makeFetch({}),
      decodeImage,
      cityJsonDocument: { type: "NotCityJSON" },
    });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(1); // the OSM building, untouched
    const cityJsonSource = r.value.sources.find((s) => s.label === "CityJSON / LoD2 document");
    expect(cityJsonSource?.status).toBe("failed");
    expect(cityJsonSource?.detail).toContain("CityJSON");
    expect(r.value.failures.some((f) => f.kind === "malformed-input")).toBe(true);
  });

  it("high-quality terrain unavailable: first DEM source fails, second (fallback) succeeds", async () => {
    const primary: DemSource = {
      id: "primary-dem",
      label: "Primary DEM (down)",
      encoding: "terrarium",
      tileSize: 256,
      maxZoom: 15,
      urlTemplate: "https://dem-primary.invalid/{z}/{x}/{y}.png",
      attributionUrl: "https://dem-primary.invalid/attribution",
      model: "DTM",
      datasetId: "primary-dtm",
          quality: "authoritative",
    };
    const secondary: DemSource = { ...TERRARIUM_SOURCE, id: "secondary-dem", label: "Secondary DEM (healthy)" };
    const fetchImpl = (async (url: string) => {
      if (url === DEFAULT_ENDPOINT) {
        return new Response(overpassBody, { status: 200, headers: { "Content-Type": "application/json" } });
      }
      if (url.startsWith("https://dem-primary.invalid/")) return new Response("down", { status: 500 });
      return new Response(new Uint8Array([0]), { status: 200 });
    }) as unknown as typeof fetch;

    const r = await loadScene({ bbox, fetchImpl, decodeImage, demSources: [primary, secondary] });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.terrain).toBeDefined();
    expect(r.value.terrainRef?.provider).toBe("secondary-dem");
    const terrainSource = r.value.sources.find((s) => s.kind === "terrain")!;
    expect(terrainSource.status).toBe("loaded");
    expect(terrainSource.detail).toContain("fell back");
    expect(r.value.terrainQuality?.assumptions.some((a) => a.includes("fallback"))).toBe(true);
  });

  it("provider timeout: OSM fetch aborts with a timeout -> failed source, buildings still return, no throw", async () => {
    const fetchImpl = (async (url: string) => {
      if (url === DEFAULT_ENDPOINT) {
        const e = new DOMException("timed out", "TimeoutError");
        throw e;
      }
      return new Response(new Uint8Array([0]), { status: 200 });
    }) as unknown as typeof fetch;
    const r = await loadScene({ bbox, fetchImpl, decodeImage });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(0);
    const buildingsSource = r.value.sources.find((s) => s.kind === "buildings");
    expect(buildingsSource?.status).toBe("failed");
    expect(r.value.failures.some((f) => f.kind === "provider-unavailable")).toBe(true);
    // Terrain is unaffected: it is an independent fetch.
    expect(r.value.terrain).toBeDefined();
  });

  it("empty provider response: OSM returns zero elements -> 0 buildings, loaded (not failed), no failures", async () => {
    const emptyFetch = (async (url: string) => {
      if (url === DEFAULT_ENDPOINT) {
        return new Response(JSON.stringify({ elements: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(new Uint8Array([0]), { status: 200 });
    }) as unknown as typeof fetch;
    const r = await loadScene({ bbox, fetchImpl: emptyFetch, decodeImage });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(0);
    const buildingsSource = r.value.sources.find((s) => s.kind === "buildings");
    // Empty is not an error: the provider answered, it just had nothing to say.
    expect(buildingsSource?.status).toBe("loaded");
    expect(r.value.failures).toEqual([]);
    expect(r.value.heightQuality).toEqual({ surveyed: 0, explicit: 0, derived: 0, levels: 0, inferred: 0, default: 0 });
  });

  it("partial provider coverage: one of two DEM tiles fails -> grid still loads, partial coverage recorded, no fabricated confidence", async () => {
    const z = 6;
    const nw = tilePixelToLonLat({ z, x: 10, y: 10 }, 0, 0, 256);
    const se = tilePixelToLonLat({ z, x: 11, y: 10 }, 255, 255, 256);
    const wideBbox = { south: se.lat, west: nw.lon, north: nw.lat, east: se.lon };
    // Sanity: this bbox really spans exactly tiles x=10 and x=11 at z=6.
    expect(lonLatToTile(nw.lon, nw.lat, z).x).toBe(10);
    expect(lonLatToTile(se.lon, se.lat, z).x).toBe(11);

    const partialFetch = (async (url: string) => {
      if (url === DEFAULT_ENDPOINT) {
        return new Response(JSON.stringify({ elements: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      const m = /\/(\d+)\/(\d+)\/(\d+)\.png$/.exec(url);
      const x = m ? Number(m[2]) : -1;
      if (x === 11) return new Response("tile missing", { status: 404 });
      return new Response(new Uint8Array([0]), { status: 200 });
    }) as unknown as typeof fetch;

    const r = await loadScene({ bbox: wideBbox, fetchImpl: partialFetch, decodeImage, demZoom: z });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.terrain).toBeDefined(); // the tile that succeeded is enough to load a grid
    expect(r.value.terrainQuality?.issues).toContain("coarse-terrain");
    expect(r.value.terrainQuality?.assumptions.some((a) => a.includes("partial DEM coverage"))).toBe(true);
    expect(r.value.terrainQuality?.assumptions.some((a) => a.includes("1 of 2"))).toBe(true);
    // No confidence is invented for the missing tile: quality stays the
    // source's own declared level (Terrarium: "derived"), never upgraded.
    expect(r.value.terrainQuality?.level).toBe(TERRARIUM_SOURCE.quality);
  });

  it("one building provider fails while another succeeds: Overture malformed, OSM loaded, provenance retained", async () => {
    const r = await loadScene({
      bbox,
      fetchImpl: makeFetch({}),
      decodeImage,
      overtureBuildings: "not a valid overture payload",
    });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.buildingCount).toBe(1);
    expect(r.value.scene.buildings[0]!.source.provider).toBe("osm");
    const overtureSource = r.value.sources.find((s) => s.label === "Overture Maps buildings")!;
    expect(overtureSource.status).toBe("failed");
    const osmSource = r.value.sources.find((s) => s.kind === "buildings" && s.label !== "Overture Maps buildings")!;
    expect(osmSource.status).toBe("loaded");
    expect(r.value.failures.some((f) => f.kind === "malformed-input")).toBe(true);
    // Nothing about the OSM building's own quality was touched by the outage.
    expect(r.value.heightQuality).toEqual({ surveyed: 0, explicit: 1, derived: 0, levels: 0, inferred: 0, default: 0 });
  });
});
