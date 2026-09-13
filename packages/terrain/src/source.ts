// DEM transport: turns a WGS84 bbox into an `ElevationGrid` by fetching XYZ
// raster tiles, decoding them to pixels, and handing pixels to `decodeDemTile`.
// No retry loop (see provider-osm/transport.ts): a slow/rate-limited tile
// provider should not hold the caller hostage. A tile that fails becomes a
// `Failure` in the result, not a thrown exception and not a filled-in guess.

import { err, ok, type Result, type Failure } from "@opensun/data-model";
import { type DemEncoding, decodeDemTile } from "./dem.js";
import { type ElevationGrid, tileKey } from "./grid.js";
import { lonLatToTile } from "./tile.js";

export type DemSource = {
  /** Attribution/provenance string for the UI, e.g. "AWS Terrain Tiles (Mapzen/Terrarium)". */
  readonly label: string;
  readonly encoding: DemEncoding;
  readonly tileSize: number;
  readonly maxZoom: number;
  /** `{z}/{x}/{y}` template. */
  readonly urlTemplate: string;
  readonly attributionUrl: string;
};

export const TERRARIUM_SOURCE: DemSource = {
  label: "AWS Terrain Tiles (Mapzen/Terrarium)",
  encoding: "terrarium",
  tileSize: 256,
  maxZoom: 15,
  urlTemplate: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png",
  attributionUrl: "https://github.com/tilezen/joerd/blob/master/docs/attribution.md",
};

const PROVIDER = "dem-tiles";
const DEFAULT_MAX_TILES = 16;
const DEFAULT_TIMEOUT_MS = 15_000;

export type LoadElevationGridRequest = {
  readonly bbox: { south: number; west: number; north: number; east: number };
  readonly zoom: number;
  readonly fetchImpl: typeof fetch;
  /** Decodes one tile's bytes to pixels. Injected so Node tests need no canvas. */
  readonly decodeImage: (
    bytes: ArrayBuffer,
  ) => Promise<{ width: number; height: number; rgba: Uint8ClampedArray }>;
  readonly source?: DemSource;
  readonly timeoutMs?: number;
  /** Refuse to fetch more than this many tiles. Default 16. */
  readonly maxTiles?: number;
};

export type ElevationGridLoad = {
  readonly grid: ElevationGrid;
  readonly source: DemSource;
  readonly requestedTiles: number;
  readonly loadedTiles: number;
  /** One per tile that failed; the grid still covers the tiles that succeeded. */
  readonly failures: readonly Failure[];
};

const validateRequest = (r: LoadElevationGridRequest): string | undefined => {
  const { bbox, zoom, source = TERRARIUM_SOURCE } = r;
  for (const [k, v] of Object.entries(bbox)) {
    if (!Number.isFinite(v)) return `bbox.${k} is not finite`;
  }
  if (bbox.south < -90 || bbox.north > 90 || bbox.south >= bbox.north) {
    return "bbox latitudes out of order or range";
  }
  if (bbox.west < -180 || bbox.east > 180 || bbox.west >= bbox.east) {
    return "bbox longitudes out of order or range";
  }
  if (!Number.isInteger(zoom) || zoom < 0 || zoom > source.maxZoom) {
    return `zoom ${zoom} must be an integer in 0..${source.maxZoom}`;
  }
  return undefined;
};

function tileUrl(source: DemSource, z: number, x: number, y: number): string {
  return source.urlTemplate.replace("{z}", String(z)).replace("{x}", String(x)).replace("{y}", String(y));
}

async function fetchOneTile(
  source: DemSource,
  fetchImpl: typeof fetch,
  decodeImage: LoadElevationGridRequest["decodeImage"],
  timeoutMs: number,
  z: number,
  x: number,
  y: number,
): Promise<Result<{ x: number; y: number; tile: import("./dem.js").DemTile }>> {
  const url = tileUrl(source, z, x, y);
  let response: Response;
  try {
    response = await fetchImpl(url, { signal: AbortSignal.timeout(timeoutMs) });
  } catch (cause) {
    const name = cause instanceof Error ? cause.name : "";
    const detail =
      name === "TimeoutError" || name === "AbortError"
        ? `DEM tile ${z}/${x}/${y} timed out after ${timeoutMs} ms`
        : `DEM tile ${z}/${x}/${y} request failed: ${cause instanceof Error ? cause.message : String(cause)}`;
    return err({ kind: "provider-unavailable", detail, provider: PROVIDER });
  }
  if (!response.ok) {
    let excerpt = "";
    try {
      excerpt = (await response.text()).trim().slice(0, 200);
    } catch {
      // body unreadable; report the status alone
    }
    return err({
      kind: "provider-unavailable",
      detail: `DEM tile ${z}/${x}/${y} returned HTTP ${response.status}${excerpt.length > 0 ? `: ${excerpt}` : ""}`,
      provider: PROVIDER,
    });
  }

  let bytes: ArrayBuffer;
  try {
    bytes = await response.arrayBuffer();
  } catch (cause) {
    return err({
      kind: "provider-unavailable",
      detail: `DEM tile ${z}/${x}/${y} body could not be read: ${cause instanceof Error ? cause.message : String(cause)}`,
      provider: PROVIDER,
    });
  }

  let pixels: { width: number; height: number; rgba: Uint8ClampedArray };
  try {
    pixels = await decodeImage(bytes);
  } catch (cause) {
    return err({
      kind: "provider-unavailable",
      detail: `DEM tile ${z}/${x}/${y} image decode failed: ${cause instanceof Error ? cause.message : String(cause)}`,
      provider: PROVIDER,
    });
  }

  // decodeDemTile reads raw bytes; Uint8ClampedArray and Uint8Array share a
  // buffer layout, so view the same bytes without copying.
  const rgba = new Uint8Array(pixels.rgba.buffer, pixels.rgba.byteOffset, pixels.rgba.byteLength);
  const decoded = decodeDemTile(source.encoding, rgba, pixels.width, pixels.height);
  if (!decoded.ok) return decoded;
  return ok({ x, y, tile: decoded.value });
}

/** Turns a WGS84 bbox at one zoom into an `ElevationGrid`, fetching and decoding each covering tile. */
export async function loadElevationGrid(
  r: LoadElevationGridRequest,
): Promise<Result<ElevationGridLoad>> {
  const source = r.source ?? TERRARIUM_SOURCE;
  const validationError = validateRequest(r);
  if (validationError !== undefined) return err({ kind: "malformed-input", detail: validationError });

  const { bbox, zoom } = r;
  const nw = lonLatToTile(bbox.west, bbox.north, zoom);
  const se = lonLatToTile(bbox.east, bbox.south, zoom);
  const xMin = Math.min(nw.x, se.x);
  const xMax = Math.max(nw.x, se.x);
  const yMin = Math.min(nw.y, se.y);
  const yMax = Math.max(nw.y, se.y);

  const coords: { x: number; y: number }[] = [];
  for (let x = xMin; x <= xMax; x++) {
    for (let y = yMin; y <= yMax; y++) {
      coords.push({ x, y });
    }
  }
  coords.sort((a, b) => a.x - b.x || a.y - b.y);

  const maxTiles = r.maxTiles ?? DEFAULT_MAX_TILES;
  if (coords.length > maxTiles) {
    return err({
      kind: "malformed-input",
      detail: `DEM request would fetch ${coords.length} tiles, exceeding maxTiles ${maxTiles}`,
    });
  }

  const timeoutMs = r.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  const results = await Promise.all(
    coords.map((c) => fetchOneTile(source, r.fetchImpl, r.decodeImage, timeoutMs, zoom, c.x, c.y)),
  );

  const tiles = new Map<string, import("./dem.js").DemTile>();
  const failures: Failure[] = [];
  for (const result of results) {
    if (result.ok) {
      tiles.set(tileKey(result.value.x, result.value.y), result.value.tile);
    } else {
      failures.push(result.failure);
    }
  }
  failures.sort((a, b) => a.detail.localeCompare(b.detail));

  if (tiles.size === 0) {
    return err({
      kind: "provider-unavailable",
      detail: `all ${coords.length} DEM tile(s) failed to load`,
      provider: PROVIDER,
    });
  }

  const grid: ElevationGrid = { zoom, tileSize: source.tileSize, tiles };
  return ok({
    grid,
    source,
    requestedTiles: coords.length,
    loadedTiles: tiles.size,
    failures,
  });
}

/** Browser image decode via createImageBitmap + OffscreenCanvas. Pass as `decodeImage`. */
export async function decodeImageBitmap(
  bytes: ArrayBuffer,
): Promise<{ width: number; height: number; rgba: Uint8ClampedArray }> {
  const blob = new Blob([bytes]);
  const bitmap = await createImageBitmap(blob);
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
  const ctx = canvas.getContext("2d");
  if (ctx === null) throw new Error("OffscreenCanvas 2d context unavailable");
  ctx.drawImage(bitmap, 0, 0);
  const imageData = ctx.getImageData(0, 0, bitmap.width, bitmap.height);
  return { width: bitmap.width, height: bitmap.height, rgba: imageData.data };
}
