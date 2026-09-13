import { describe, expect, it } from "vitest";
import { loadElevationGrid, type DemSource, type LoadElevationGridRequest } from "./source.js";
import { tilePixelToLonLat, tileToLonLat } from "./tile.js";
import { sampleElevation, tileKey } from "./grid.js";

// Test fixture: a tiny 4x4 source so tests stay fast and easy to hand-compute.
const TEST_SOURCE: DemSource = {
  label: "test fixture",
  encoding: "terrarium",
  tileSize: 4,
  maxZoom: 10,
  urlTemplate: "https://example.com/dem/{z}/{x}/{y}.png",
  attributionUrl: "https://example.com/attribution",
};
const TILE_SIZE = TEST_SOURCE.tileSize;

/** Every pixel of tile (x,y) decodes to a uniform elevation derived from x,y. */
function expectedElevation(x: number, y: number): number {
  return (x & 0xff) * 256 + (y & 0xff) - 32768;
}

type FetchOpts = {
  fail404?: ReadonlySet<string>;
  fail500?: ReadonlySet<string>;
  throwFor?: ReadonlySet<string>;
  alwaysFail?: boolean;
};

function makeFetch(opts: FetchOpts = {}): typeof fetch {
  return (async (url: string | URL) => {
    const m = /\/(\d+)\/(\d+)\/(\d+)\.png$/.exec(String(url));
    if (m === null) throw new Error(`test fetch stub: unexpected url ${String(url)}`);
    const [, z, x, y] = m;
    const key = `${z}/${x}/${y}`;
    if (opts.throwFor?.has(key) === true) throw new Error("simulated network failure");
    if (opts.alwaysFail === true || opts.fail500?.has(key) === true) {
      return { ok: false, status: 500, text: async () => "internal error" } as unknown as Response;
    }
    if (opts.fail404?.has(key) === true) {
      return { ok: false, status: 404, text: async () => "tile not found" } as unknown as Response;
    }
    const bytes = new Uint8Array([Number(x) & 0xff, Number(y) & 0xff]);
    return { ok: true, status: 200, arrayBuffer: async () => bytes.buffer } as unknown as Response;
  }) as typeof fetch;
}

/** Decodes the two bytes the fetch stub embeds back into a uniform TILE_SIZE x TILE_SIZE tile. */
const decodeImage: LoadElevationGridRequest["decodeImage"] = async (bytes) => {
  const view = new Uint8Array(bytes);
  const x = view[0] as number;
  const y = view[1] as number;
  const rgba = new Uint8ClampedArray(TILE_SIZE * TILE_SIZE * 4);
  for (let i = 0; i < TILE_SIZE * TILE_SIZE; i++) {
    rgba[i * 4] = x;
    rgba[i * 4 + 1] = y;
    rgba[i * 4 + 2] = 0;
    rgba[i * 4 + 3] = 255;
  }
  return { width: TILE_SIZE, height: TILE_SIZE, rgba };
};

const neverFetch: typeof fetch = (async () => {
  throw new Error("validation should short-circuit before fetch");
}) as unknown as typeof fetch;

/** bbox that covers exactly the tiles [x0..x1] x [y0..y1] at zoom z, no more, no less. */
function bboxForTiles(z: number, x0: number, y0: number, x1: number, y1: number) {
  const nw = tileToLonLat({ z, x: x0, y: y0 });
  const se = tilePixelToLonLat({ z, x: x1, y: y1 }, TILE_SIZE - 1, TILE_SIZE - 1, TILE_SIZE);
  return { west: nw.lon, north: nw.lat, east: se.lon, south: se.lat };
}

const Z = 5;

describe("loadElevationGrid", () => {
  it("happy path: sampleElevation matches the hand-computed value from synthetic pixels", async () => {
    const bbox = bboxForTiles(Z, 10, 10, 10, 10);
    const result = await loadElevationGrid({
      bbox,
      zoom: Z,
      fetchImpl: makeFetch(),
      decodeImage,
      source: TEST_SOURCE,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.requestedTiles).toBe(1);
    expect(result.value.loadedTiles).toBe(1);
    expect(result.value.failures).toHaveLength(0);

    const centre = tilePixelToLonLat({ z: Z, x: 10, y: 10 }, 2, 2, TILE_SIZE);
    const sample = sampleElevation(result.value.grid, centre.lon, centre.lat);
    expect(sample.ok).toBe(true);
    if (sample.ok) expect(sample.value).toBeCloseTo(expectedElevation(10, 10), 6);
  });

  it("requests exactly 4 tiles for a bbox spanning 2x2 tiles, keyed by tileKey", async () => {
    const bbox = bboxForTiles(Z, 10, 10, 11, 11);
    const result = await loadElevationGrid({
      bbox,
      zoom: Z,
      fetchImpl: makeFetch(),
      decodeImage,
      source: TEST_SOURCE,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.requestedTiles).toBe(4);
    expect(result.value.loadedTiles).toBe(4);
    const keys = [...result.value.grid.tiles.keys()].sort();
    expect(keys).toEqual(
      [tileKey(10, 10), tileKey(10, 11), tileKey(11, 10), tileKey(11, 11)].sort(),
    );
  });

  it("one tile 404s: reports a failure, keeps the rest of the grid, and holes the missing tile", async () => {
    const bbox = bboxForTiles(Z, 10, 10, 11, 11);
    const result = await loadElevationGrid({
      bbox,
      zoom: Z,
      fetchImpl: makeFetch({ fail404: new Set([`${Z}/11/11`]) }),
      decodeImage,
      source: TEST_SOURCE,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.requestedTiles).toBe(4);
    expect(result.value.loadedTiles).toBe(3);
    expect(result.value.failures).toHaveLength(1);
    expect(result.value.failures[0]?.kind).toBe("provider-unavailable");

    const okCentre = tilePixelToLonLat({ z: Z, x: 10, y: 10 }, 2, 2, TILE_SIZE);
    const okSample = sampleElevation(result.value.grid, okCentre.lon, okCentre.lat);
    expect(okSample.ok).toBe(true);
    if (okSample.ok) expect(okSample.value).toBeCloseTo(expectedElevation(10, 10), 6);

    const holeCentre = tilePixelToLonLat({ z: Z, x: 11, y: 11 }, 2, 2, TILE_SIZE);
    const holeSample = sampleElevation(result.value.grid, holeCentre.lon, holeCentre.lat);
    expect(holeSample.ok).toBe(false);
    if (!holeSample.ok) expect(holeSample.failure.kind).toBe("data-limitation");
  });

  it("returns provider-unavailable when every tile fails", async () => {
    const bbox = bboxForTiles(Z, 10, 10, 11, 11);
    const result = await loadElevationGrid({
      bbox,
      zoom: Z,
      fetchImpl: makeFetch({ alwaysFail: true }),
      decodeImage,
      source: TEST_SOURCE,
    });
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.failure.kind).toBe("provider-unavailable");
  });

  it("rejects malformed bboxes and zooms as malformed-input, without fetching", async () => {
    const base = bboxForTiles(Z, 10, 10, 10, 10);
    const cases: LoadElevationGridRequest[] = [
      { bbox: { ...base, south: base.north, north: base.south }, zoom: Z, fetchImpl: neverFetch, decodeImage, source: TEST_SOURCE },
      { bbox: { ...base, west: Number.NaN }, zoom: Z, fetchImpl: neverFetch, decodeImage, source: TEST_SOURCE },
      { bbox: { south: -95, west: base.west, north: base.north, east: base.east }, zoom: Z, fetchImpl: neverFetch, decodeImage, source: TEST_SOURCE },
      { bbox: base, zoom: 1.5, fetchImpl: neverFetch, decodeImage, source: TEST_SOURCE },
      { bbox: base, zoom: -1, fetchImpl: neverFetch, decodeImage, source: TEST_SOURCE },
      { bbox: base, zoom: TEST_SOURCE.maxZoom + 1, fetchImpl: neverFetch, decodeImage, source: TEST_SOURCE },
    ];
    for (const request of cases) {
      const result = await loadElevationGrid(request);
      expect(result.ok).toBe(false);
      if (!result.ok) expect(result.failure.kind).toBe("malformed-input");
    }
  });

  it("refuses to exceed maxTiles rather than silently truncating", async () => {
    const bbox = bboxForTiles(Z, 10, 10, 14, 14); // 5x5 = 25 tiles
    const result = await loadElevationGrid({
      bbox,
      zoom: Z,
      fetchImpl: neverFetch,
      decodeImage,
      source: TEST_SOURCE,
    });
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.failure.kind).toBe("malformed-input");
      expect(result.failure.detail).toContain("25");
    }
  });

  it("classifies a network throw and an HTTP 500 instead of throwing", async () => {
    const bbox = bboxForTiles(Z, 10, 10, 10, 10);

    const thrown = await loadElevationGrid({
      bbox,
      zoom: Z,
      fetchImpl: makeFetch({ throwFor: new Set([`${Z}/10/10`]) }),
      decodeImage,
      source: TEST_SOURCE,
    });
    expect(thrown.ok).toBe(false);
    if (!thrown.ok) expect(thrown.failure.kind).toBe("provider-unavailable");

    const serverError = await loadElevationGrid({
      bbox,
      zoom: Z,
      fetchImpl: makeFetch({ fail500: new Set([`${Z}/10/10`]) }),
      decodeImage,
      source: TEST_SOURCE,
    });
    expect(serverError.ok).toBe(false);
    if (!serverError.ok) expect(serverError.failure.kind).toBe("provider-unavailable");
  });
});
