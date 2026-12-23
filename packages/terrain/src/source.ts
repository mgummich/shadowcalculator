// DEM transport: turns a WGS84 bbox into an `ElevationGrid` by fetching XYZ
// raster tiles, decoding them to pixels, and handing pixels to `decodeDemTile`.
// No retry loop (see provider-osm/transport.ts): a slow/rate-limited tile
// provider should not hold the caller hostage. A tile that fails becomes a
// `Failure` in the result, not a thrown exception and not a filled-in guess.

import {
  err,
  ok,
  dataQuality,
  type Result,
  type Failure,
  type DataQualityLevel,
  type DataQualityResult,
  type DataQualityIssue,
  type DataSourceRef,
  type TerrainModel,
  type TerrainRef,
} from "@opensun/data-model";
import { type DemEncoding, decodeDemTile } from "./dem.js";
import { type ElevationGrid, tileKey } from "./grid.js";
import { lonLatToTile } from "./tile.js";

export type DemSource = {
  /** Stable machine id, e.g. "terrarium". Used as `TerrainRef.provider`. */
  readonly id: string;
  /** Attribution/provenance string for the UI, e.g. "AWS Terrain Tiles (Mapzen/Terrarium)". */
  readonly label: string;
  readonly encoding: DemEncoding;
  readonly tileSize: number;
  readonly maxZoom: number;
  /** `{z}/{x}/{y}` template. */
  readonly urlTemplate: string;
  readonly attributionUrl: string;
  /**
   * DTM (bare earth) vs DSM (surface, includes buildings/canopy) vs unknown.
   * Scientifically load-bearing: a DSM combined with separately-modelled
   * building obstacles double-counts those buildings. See `buildDemQuality`.
   */
  readonly model: TerrainModel;
  /** Stable dataset id, e.g. "aws-terrarium". Used as `TerrainRef.datasetId`. */
  readonly datasetId: string;
  readonly verticalDatum?: string;
  readonly version?: string;
  /** How much to trust the elevations this source returns. */
  readonly quality: DataQualityLevel;
};

// AWS Terrain Tiles (tilezen joerd) is a MIXED mosaic: SRTM, USGS 3DEP,
// Kartverket, EU-DEM, Geoscience Australia and others, blended per-tile with
// no per-pixel provenance (docs/LICENSING.md).
//
// `model` is "unknown", NOT "DTM". The inputs do not agree on what surface
// they measure: USGS 3DEP and Kartverket are lidar-derived bare earth (DTM),
// but SRTM is C-band radar that reflects off the CANOPY AND ROOFTOPS — NASA
// documents it as a reflective surface model, i.e. DSM-like wherever there is
// forest or dense building. EU-DEM is itself a blend of both kinds. A mosaic
// that silently mixes bare-earth and reflective-surface pixels is neither a
// DTM nor a DSM, and claiming either would be a scientific claim the data does
// not support: over a wooded or built-up SRTM tile, treating the value as bare
// ground puts the observer on top of the canopy.
// `quality: "derived"` reflects the resampling/blending on top of that.
export const TERRARIUM_SOURCE: DemSource = {
  id: "terrarium",
  label: "AWS Terrain Tiles (Mapzen/Terrarium)",
  encoding: "terrarium",
  tileSize: 256,
  maxZoom: 15,
  urlTemplate: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png",
  attributionUrl: "https://github.com/tilezen/joerd/blob/master/docs/attribution.md",
  model: "unknown",
  datasetId: "aws-terrarium",
  quality: "derived",
};

// Mapbox Terrain-RGB: same encoding family idea as Terrarium, different byte
// packing (decodeDemPixel already supports "mapbox" — see dem.ts). Also a
// blended mosaic built largely on SRTM/ASTER, both of which are reflective
// surface measurements rather than bare earth, so `model` is "unknown" for the
// same reason as TERRARIUM_SOURCE. Access
// requires a Mapbox account/token and is subject to Mapbox's ToS — NOT a
// no-strings-attached open endpoint like Terrarium; see the report to the
// integrator for exactly what docs/LICENSING.md is missing for this source.
export const MAPBOX_TERRAIN_RGB_SOURCE: DemSource = {
  id: "mapbox-terrain-rgb",
  label: "Mapbox Terrain-RGB",
  encoding: "mapbox",
  tileSize: 256,
  maxZoom: 15,
  urlTemplate: "https://api.mapbox.com/v4/mapbox.terrain-rgb/{z}/{x}/{y}.pngraw?access_token={MAPBOX_ACCESS_TOKEN}",
  attributionUrl: "https://docs.mapbox.com/data/tilesets/reference/mapbox-terrain-rgb-v1/",
  model: "unknown",
  datasetId: "mapbox-terrain-rgb-v1",
  quality: "derived",
};

const PROVIDER = "dem-tiles";
const DEFAULT_MAX_TILES = 16;
const DEFAULT_TIMEOUT_MS = 15_000;

/**
 * Web Mercator scale constant: metres per pixel at zoom 0, equator, 256px
 * tiles. Ground resolution at any zoom/latitude/tile size follows from it.
 */
const WEB_MERCATOR_METRES_PER_PIXEL_Z0 = 156543.03392;

/**
 * Below this actual ground resolution (metres/pixel), the DEM is coarse
 * enough to miss building-scale terrain features (kerbs, small rises) that
 * matter for shadow casting at typical building/lot scales (~10-30 m). Chosen
 * as a round number above Terrarium's/Mapbox's best-case ~4.8 m/px at zoom 15
 * equator, so a request at a lower zoom or high latitude correctly trips it.
 */
const COARSE_TERRAIN_RESOLUTION_THRESHOLD_M = 30;

/**
 * Actual ground resolution (metres/pixel) of a DEM tile at a given zoom and
 * latitude — what the UI must show, not a dataset's nominal best-case figure.
 * Web Mercator: metres/pixel shrinks by cos(lat) away from the equator and
 * halves each zoom level; tile size scales it further (a 512px tile covers
 * the same ground in more pixels than a 256px tile, so it is finer).
 */
export function demResolutionMetres(source: DemSource, zoom: number, latitudeDegrees: number): number {
  const metresPerPixelAt256 =
    (WEB_MERCATOR_METRES_PER_PIXEL_Z0 * Math.cos((latitudeDegrees * Math.PI) / 180)) / 2 ** zoom;
  return metresPerPixelAt256 * (256 / source.tileSize);
}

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
  /** Resolved provenance: provider, dataset, ACTUAL resolution, model, datum, version, quality. */
  readonly terrainRef: TerrainRef;
  /** Level, issues, sources and assumptions for this load. Never a bare number. */
  readonly quality: DataQualityResult;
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

/**
 * Builds the `DataQualityResult` for one load. Partial coverage and DSM
 * double-counting are both surfaced as assumptions, never silently dropped.
 */
function buildDemQuality(
  source: DemSource,
  resolutionMetres: number,
  requestedTiles: number,
  loadedTiles: number,
): DataQualityResult {
  const sourceRef: DataSourceRef = { provider: source.id, dataset: source.datasetId, ...(source.version === undefined ? {} : { version: source.version }) };
  const issues: DataQualityIssue[] = [];
  const assumptions: string[] = [];

  const isCoarse = resolutionMetres > COARSE_TERRAIN_RESOLUTION_THRESHOLD_M;
  const isPartial = loadedTiles < requestedTiles;
  if (isCoarse || isPartial) issues.push("coarse-terrain");
  if (isPartial) {
    assumptions.push(
      `partial DEM coverage: ${loadedTiles} of ${requestedTiles} requested tile(s) loaded; the rest are holes, not interpolated`,
    );
  }
  if (source.model === "DSM") {
    assumptions.push(
      "terrain source is a DSM (surface model): elevations already include buildings and vegetation. Combining this with separately-modelled building/vegetation obstacles double-counts them.",
    );
  }
  if (source.model === "unknown") {
    assumptions.push(
      "terrain source does not state whether it measures bare earth (DTM) or the reflective surface (DSM); it may already include canopy and rooftops in places, which would double-count them against separately-modelled obstacles.",
    );
  }

  return dataQuality(source.quality, sourceRef, issues, assumptions);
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
  // Actual resolution, not the nominal one: evaluated at the bbox's centre
  // latitude, since Web Mercator resolution varies with latitude.
  const centreLatitude = (bbox.south + bbox.north) / 2;
  const resolutionMetres = demResolutionMetres(source, zoom, centreLatitude);
  const quality = buildDemQuality(source, resolutionMetres, coords.length, tiles.size);
  const terrainRef: TerrainRef = {
    provider: source.id,
    datasetId: source.datasetId,
    resolutionMetres,
    model: source.model,
    ...(source.verticalDatum === undefined ? {} : { verticalDatum: source.verticalDatum }),
    ...(source.version === undefined ? {} : { version: source.version }),
    quality,
  };
  return ok({
    grid,
    source,
    requestedTiles: coords.length,
    loadedTiles: tiles.size,
    failures,
    terrainRef,
    quality,
  });
}

/**
 * Tries `sources` in list order, returning the first one that loads a usable
 * grid. Deterministic: no scoring, no racing, just a loop over the existing
 * single-source loader. If every source fails, returns the last failure
 * wrapped with which sources were tried.
 *
 * ponytail: no retry, no caching across calls — add if measurement shows
 * repeated fallback churn is a real cost.
 */
export async function loadElevationGridWithFallback(
  r: Omit<LoadElevationGridRequest, "source"> & { readonly sources: readonly DemSource[] },
): Promise<Result<ElevationGridLoad>> {
  const { sources, ...rest } = r;
  if (sources.length === 0) {
    return err({ kind: "malformed-input", detail: "loadElevationGridWithFallback requires at least one source" });
  }

  const failedSources: string[] = [];
  for (const source of sources) {
    const result = await loadElevationGrid({ ...rest, source });
    if (result.ok) {
      if (failedSources.length === 0) return result;
      const quality: DataQualityResult = {
        ...result.value.quality,
        assumptions: [
          ...result.value.quality.assumptions,
          `fallback: used "${source.label}" after ${failedSources.join(", ")} failed`,
        ],
      };
      return ok({
        ...result.value,
        quality,
        terrainRef: { ...result.value.terrainRef, quality },
      });
    }
    failedSources.push(`"${source.label}" (${result.failure.detail})`);
  }

  return err({
    kind: "provider-unavailable",
    detail: `all ${sources.length} DEM source(s) failed: ${failedSources.join("; ")}`,
    provider: PROVIDER,
  });
}


