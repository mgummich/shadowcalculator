import { describe, expect, it } from "vitest";
import {
  MAPBOX_TERRAIN_RGB_SOURCE,
  TERRARIUM_SOURCE,
  demResolutionMetres,
  loadElevationGrid,
  loadElevationGridWithFallback,
  type DemSource,
  type LoadElevationGridRequest,
} from "./source.js";
import { tilePixelToLonLat, tileToLonLat } from "./tile.js";
import { sampleElevation, tileKey } from "./grid.js";

// Test fixture: a tiny 4x4 source so tests stay fast and easy to hand-compute.
const TEST_SOURCE: DemSource = {
  id: "test-fixture",
  label: "test fixture",
  encoding: "terrarium",
  tileSize: 4,
  maxZoom: 10,
  urlTemplate: "https://example.com/dem/{z}/{x}/{y}.png",
  attributionUrl: "https://example.com/attribution",
  model: "DTM",
  datasetId: "test-fixture-dtm",
  quality: "authoritative",
};

// A second fixture that always fails (bad URL pattern never matched by the
// happy-path fetch stub) to exercise loadElevationGridWithFallback.
const UNAVAILABLE_SOURCE: DemSource = {
  ...TEST_SOURCE,
  id: "unavailable-fixture",
  label: "unavailable fixture",
};

const DSM_TEST_SOURCE: DemSource = {
  ...TEST_SOURCE,
  id: "dsm-fixture",
  label: "dsm fixture",
  model: "DSM",
  datasetId: "test-fixture-dsm",
  quality: "derived",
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

/** Decodes the two bytes the fetch stub embeds back into a uniform size x size tile. */
function makeDecodeImage(size: number): LoadElevationGridRequest["decodeImage"] {
  return async (bytes) => {
    const view = new Uint8Array(bytes);
    const x = view[0] as number;
    const y = view[1] as number;
    const rgba = new Uint8ClampedArray(size * size * 4);
    for (let i = 0; i < size * size; i++) {
      rgba[i * 4] = x;
      rgba[i * 4 + 1] = y;
      rgba[i * 4 + 2] = 0;
      rgba[i * 4 + 3] = 255;
    }
    return { width: size, height: size, rgba };
  };
}
const decodeImage = makeDecodeImage(TILE_SIZE);

// A source with a realistic 256px tile size, used only for resolution/quality
// tests where the tiny 4x4 fixture's exaggerated (256/4=64x) scale factor
// would make every load look artificially coarse regardless of zoom.
const FINE_SOURCE: DemSource = { ...TEST_SOURCE, id: "fine-fixture", tileSize: 256, maxZoom: 20 };
const decodeImageFine = makeDecodeImage(FINE_SOURCE.tileSize);

const neverFetch: typeof fetch = (async () => {
  throw new Error("validation should short-circuit before fetch");
}) as unknown as typeof fetch;

/** bbox that covers exactly the tiles [x0..x1] x [y0..y1] at zoom z, no more, no less. */
function bboxForTiles(z: number, x0: number, y0: number, x1: number, y1: number, tileSize = TILE_SIZE) {
  const nw = tileToLonLat({ z, x: x0, y: y0 });
  const se = tilePixelToLonLat({ z, x: x1, y: y1 }, tileSize - 1, tileSize - 1, tileSize);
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

  it("full coverage: terrainRef and quality carry the resolved provenance, no partial-coverage issue", async () => {
    // Fine zoom + realistic 256px tile size, so the actual resolution is well
    // under COARSE_TERRAIN_RESOLUTION_THRESHOLD_M and coarse-terrain must not fire.
    const fineZoom = 14;
    const bbox = bboxForTiles(fineZoom, 8000, 8000, 8000, 8000, FINE_SOURCE.tileSize);
    const result = await loadElevationGrid({
      bbox,
      zoom: fineZoom,
      fetchImpl: makeFetch(),
      decodeImage: decodeImageFine,
      source: FINE_SOURCE,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.terrainRef.provider).toBe(FINE_SOURCE.id);
    expect(result.value.terrainRef.datasetId).toBe(FINE_SOURCE.datasetId);
    expect(result.value.terrainRef.model).toBe("DTM");
    expect(result.value.terrainRef.resolutionMetres).toBeCloseTo(
      demResolutionMetres(FINE_SOURCE, fineZoom, (bbox.south + bbox.north) / 2),
      10,
    );
    expect(result.value.terrainRef.resolutionMetres).toBeLessThan(30);
    expect(result.value.quality.level).toBe(FINE_SOURCE.quality);
    expect(result.value.quality.issues).not.toContain("coarse-terrain");
    expect(result.value.terrainRef.quality).toBe(result.value.quality);
  });

  it("partial coverage: records a coarse-terrain issue and an assumption naming loaded/requested tile counts", async () => {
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
    expect(result.value.quality.issues).toContain("coarse-terrain");
    expect(result.value.quality.assumptions.some((a) => a.includes("3 of 4"))).toBe(true);
  });

  it("DSM source: quality carries the double-counting warning assumption", async () => {
    const bbox = bboxForTiles(Z, 10, 10, 10, 10);
    const result = await loadElevationGrid({
      bbox,
      zoom: Z,
      fetchImpl: makeFetch(),
      decodeImage,
      source: DSM_TEST_SOURCE,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.terrainRef.model).toBe("DSM");
    expect(result.value.quality.assumptions.some((a) => a.toLowerCase().includes("double-count"))).toBe(true);
  });

  describe("loadElevationGridWithFallback", () => {
    it("falls through to the next source when the first is entirely unavailable, recording which one failed", async () => {
      const bbox = bboxForTiles(Z, 10, 10, 10, 10);
      // Give the unavailable source a distinct URL so the stub below can single it out by host.
      const firstSource: DemSource = {
        ...UNAVAILABLE_SOURCE,
        urlTemplate: "https://unavailable.example.com/dem/{z}/{x}/{y}.png",
      };
      const fetchImpl: typeof fetch = (async (url: string | URL) => {
        if (String(url).includes("unavailable.example.com")) {
          return { ok: false, status: 500, text: async () => "down" } as unknown as Response;
        }
        const m = /\/(\d+)\/(\d+)\/(\d+)\.png$/.exec(String(url));
        if (m === null) throw new Error(`test fetch stub: unexpected url ${String(url)}`);
        const [, , x, y] = m;
        const bytes = new Uint8Array([Number(x) & 0xff, Number(y) & 0xff]);
        return { ok: true, status: 200, arrayBuffer: async () => bytes.buffer } as unknown as Response;
      }) as typeof fetch;
      const result = await loadElevationGridWithFallback({
        bbox,
        zoom: Z,
        fetchImpl,
        decodeImage,
        sources: [firstSource, TEST_SOURCE],
      });
      expect(result.ok).toBe(true);
      if (!result.ok) return;
      expect(result.value.terrainRef.provider).toBe(TEST_SOURCE.id);
      expect(
        result.value.quality.assumptions.some(
          (a) => a.includes("fallback") && a.includes(firstSource.label),
        ),
      ).toBe(true);
    });

    it("returns a single clear Result failure, not a throw, when every source fails", async () => {
      const bbox = bboxForTiles(Z, 10, 10, 10, 10);
      const result = await loadElevationGridWithFallback({
        bbox,
        zoom: Z,
        fetchImpl: makeFetch({ alwaysFail: true }),
        decodeImage,
        sources: [TEST_SOURCE, UNAVAILABLE_SOURCE],
      });
      expect(result.ok).toBe(false);
      if (!result.ok) {
        expect(result.failure.kind).toBe("provider-unavailable");
        expect(result.failure.detail).toContain(TEST_SOURCE.label);
        expect(result.failure.detail).toContain(UNAVAILABLE_SOURCE.label);
      }
    });
  });
});

describe("demResolutionMetres", () => {
  it("matches the hand-computed Web Mercator value at zoom 14, lat 48.14, 256px tiles", () => {
    const source: DemSource = { ...TEST_SOURCE, tileSize: 256 };
    const zoom = 14;
    const lat = 48.14;
    // Independent reference: 156543.03392 m/px at zoom 0, equator, 256px tiles,
    // scaled by cos(lat) and halved 14 times.
    expect(demResolutionMetres(source, zoom, lat)).toBeCloseTo(6.375926, 6);
    expect(demResolutionMetres(source, zoom, lat)).toBeGreaterThan(6.3);
    expect(demResolutionMetres(source, zoom, lat)).toBeLessThan(6.5);
  });

  it("scales inversely with tile size", () => {
    const base: DemSource = { ...TEST_SOURCE, tileSize: 256 };
    const doubled: DemSource = { ...TEST_SOURCE, tileSize: 512 };
    const zoom = 10;
    const lat = 0;
    expect(demResolutionMetres(doubled, zoom, lat)).toBeCloseTo(demResolutionMetres(base, zoom, lat) / 2, 10);
  });
});

describe("shipped DEM source classification", () => {
  /**
   * Guards a SCIENTIFIC claim, not a spelling. Both shipped mosaics blend
   * lidar bare-earth tiles with SRTM/ASTER radar tiles, and radar reflects off
   * canopy and rooftops. Labelling either mosaic "DTM" would assert that its
   * elevations are bare ground, which over a wooded or built-up tile would put
   * the observer on top of the canopy and silently double-count it against the
   * building obstacles. "unknown" is the only claim the data supports.
   */
  it("does not claim bare earth for the blended global mosaics", () => {
    expect(TERRARIUM_SOURCE.model).toBe("unknown");
    expect(MAPBOX_TERRAIN_RGB_SOURCE.model).toBe("unknown");
  });

  it("warns that an unclassified surface model may already contain obstacles", async () => {
    const unknownSource: DemSource = {
      ...FINE_SOURCE,
      id: "unknown-model-fixture",
      model: "unknown",
      datasetId: "test-fixture-unknown",
    };
    const load = await loadElevationGrid({
      bbox: bboxForTiles(Z, 10, 12, 10, 12, unknownSource.tileSize),
      zoom: Z,
      fetchImpl: makeFetch(),
      decodeImage: decodeImageFine,
      source: unknownSource,
    });
    if (!load.ok) throw new Error(load.failure.detail);
    expect(load.value.terrainRef.model).toBe("unknown");
    expect(load.value.quality.assumptions.some((a) => a.includes("double-count"))).toBe(true);
  });
});
