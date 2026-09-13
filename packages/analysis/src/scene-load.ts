/**
 * `loadScene` — the seam that composes the OSM provider and the DEM provider
 * into one `Scene` plus its provenance. Buildings and terrain are independent
 * network fetches: one failing never fails the other, and a failure here is
 * always reported through `sources`/`failures`, never through `err`. `err` is
 * reserved for malformed input this module itself can catch before firing a
 * request (a bad bbox).
 */
import {
  err,
  ok,
  type BuildingObstacle,
  type Failure,
  type HeightQuality,
  type Result,
  type Scene,
  type VegetationObstacle,
} from "@opensun/data-model";
import { DEFAULT_ENDPOINT, fetchOverpass, parseOverpassJson } from "@opensun/provider-osm";
import { TERRARIUM_SOURCE, loadElevationGrid } from "@opensun/terrain";
import type { TerrainInput } from "@opensun/shadow-cpu";
import { now } from "./clock.js";

/** What produced a piece of the world model. Rendered verbatim by the UI. */
export type SourceInfo = {
  readonly kind: "buildings" | "terrain" | "basemap";
  readonly label: string;
  readonly url: string;
  readonly licence: string;
  readonly status: "loaded" | "failed" | "absent";
  readonly detail?: string;
};

export type SceneLoadRequest = {
  readonly bbox: { south: number; west: number; north: number; east: number };
  readonly fetchImpl: typeof fetch;
  /** Omit to skip terrain entirely; the scene then has no DEM and says so. */
  readonly decodeImage?: (
    bytes: ArrayBuffer,
  ) => Promise<{ width: number; height: number; rgba: Uint8ClampedArray }>;
  readonly demZoom?: number;
  readonly overpassEndpoint?: string;
  readonly timeoutMs?: number;
};

export type LoadedScene = {
  readonly scene: Scene;
  /** Undefined when no DEM loaded. Every result then carries the flat-datum limitation. */
  readonly terrain?: TerrainInput;
  readonly buildingCount: number;
  readonly vegetationCount: number;
  /** Counts by heightQuality, so the UI can show how much of the scene is guessed. */
  readonly heightQuality: Readonly<Record<HeightQuality, number>>;
  readonly sources: readonly SourceInfo[];
  /** Non-fatal: malformed features, DEM holes, provider outages. Never empty-by-omission. */
  readonly failures: readonly Failure[];
  readonly timingsMs: { readonly buildings: number; readonly terrain: number; readonly total: number };
};

const DEFAULT_DEM_ZOOM = 14;
const BUILDINGS_LABEL = "OpenStreetMap via Overpass";
const BUILDINGS_LICENCE = "ODbL 1.0 — © OpenStreetMap contributors";

function bboxError(b: SceneLoadRequest["bbox"]): string | undefined {
  for (const [k, v] of Object.entries(b)) if (!Number.isFinite(v)) return `bbox.${k} is not finite`;
  if (b.south < -90 || b.north > 90 || b.south >= b.north) return "bbox latitudes out of order or range";
  if (b.west < -180 || b.east > 180 || b.west >= b.east) return "bbox longitudes out of order or range";
  return undefined;
}

const ZERO_HEIGHT_QUALITY: Readonly<Record<HeightQuality, number>> = {
  surveyed: 0,
  explicit: 0,
  levels: 0,
  inferred: 0,
  default: 0,
};

type BuildingsHalf = {
  readonly buildings: readonly BuildingObstacle[];
  readonly vegetation: readonly VegetationObstacle[];
  readonly source: SourceInfo;
  readonly failures: readonly Failure[];
};

async function loadBuildings(r: SceneLoadRequest): Promise<BuildingsHalf> {
  const endpoint = r.overpassEndpoint ?? DEFAULT_ENDPOINT;
  const raw = await fetchOverpass({
    bbox: r.bbox,
    fetchImpl: r.fetchImpl,
    endpoint,
    ...(r.timeoutMs === undefined ? {} : { timeoutMs: r.timeoutMs }),
  });
  const failed = (detail: string, failure: Failure): BuildingsHalf => ({
    buildings: [],
    vegetation: [],
    source: {
      kind: "buildings",
      label: BUILDINGS_LABEL,
      url: endpoint,
      licence: BUILDINGS_LICENCE,
      status: "failed",
      detail,
    },
    failures: [failure],
  });
  if (!raw.ok) return failed(raw.failure.detail, raw.failure);
  const parsed = parseOverpassJson(raw.value);
  if (!parsed.ok) return failed(parsed.failure.detail, parsed.failure);
  return {
    buildings: parsed.value.buildings,
    vegetation: parsed.value.vegetation,
    source: {
      kind: "buildings",
      label: BUILDINGS_LABEL,
      url: endpoint,
      licence: BUILDINGS_LICENCE,
      status: "loaded",
    },
    failures: parsed.value.failures,
  };
}

type TerrainHalf = {
  readonly terrain?: TerrainInput;
  readonly source: SourceInfo;
  readonly failures: readonly Failure[];
};

async function loadTerrain(r: SceneLoadRequest): Promise<TerrainHalf> {
  const url = TERRARIUM_SOURCE.urlTemplate;
  const licence = `Mixed per source tile; see ${TERRARIUM_SOURCE.attributionUrl}`;
  if (r.decodeImage === undefined) {
    return {
      source: {
        kind: "terrain",
        label: TERRARIUM_SOURCE.label,
        url,
        licence,
        status: "absent",
        detail: "no image decoder supplied: DEM not requested",
      },
      failures: [],
    };
  }
  const loaded = await loadElevationGrid({
    bbox: r.bbox,
    zoom: r.demZoom ?? DEFAULT_DEM_ZOOM,
    fetchImpl: r.fetchImpl,
    decodeImage: r.decodeImage,
    ...(r.timeoutMs === undefined ? {} : { timeoutMs: r.timeoutMs }),
  });
  if (!loaded.ok) {
    return {
      source: {
        kind: "terrain",
        label: TERRARIUM_SOURCE.label,
        url,
        licence,
        status: "failed",
        detail: loaded.failure.detail,
      },
      failures: [loaded.failure],
    };
  }
  return {
    // No maxDistanceMetres: `marchTerrainHorizon`'s 20 km default applies, and
    // the march reports an honest `truncation` limitation if it walks off the
    // loaded DEM tiles before reaching it — never a silent "no obstruction".
    terrain: { grid: loaded.value.grid },
    source: {
      kind: "terrain",
      label: TERRARIUM_SOURCE.label,
      url,
      licence,
      status: "loaded",
      ...(loaded.value.failures.length > 0
        ? { detail: `${loaded.value.loadedTiles}/${loaded.value.requestedTiles} tiles loaded` }
        : {}),
    },
    failures: loaded.value.failures,
  };
}

/** Buildings and terrain load INDEPENDENTLY. One failing never fails the other. */
export async function loadScene(r: SceneLoadRequest): Promise<Result<LoadedScene>> {
  const invalidBBox = bboxError(r.bbox);
  if (invalidBBox !== undefined) return err({ kind: "malformed-input", detail: invalidBBox });

  const t0 = now();
  const timeBuildings = now();
  const buildingsPromise = loadBuildings(r).then((half) => ({ half, ms: now() - timeBuildings }));
  const timeTerrain = now();
  const terrainPromise = loadTerrain(r).then((half) => ({ half, ms: now() - timeTerrain }));
  const [{ half: buildings, ms: buildingsMs }, { half: terrain, ms: terrainMs }] = await Promise.all([
    buildingsPromise,
    terrainPromise,
  ]);

  const heightQuality: Record<HeightQuality, number> = { ...ZERO_HEIGHT_QUALITY };
  for (const b of buildings.buildings) heightQuality[b.heightQuality]++;

  // Scene origin: bbox centre. A stable, request-derived anchor for the local
  // ENU frame; it need not be the observer's exact point.
  const scene: Scene = {
    origin: { lon: (r.bbox.west + r.bbox.east) / 2, lat: (r.bbox.south + r.bbox.north) / 2 },
    buildings: buildings.buildings,
    vegetation: buildings.vegetation,
  };

  return ok({
    scene,
    ...(terrain.terrain === undefined ? {} : { terrain: terrain.terrain }),
    buildingCount: buildings.buildings.length,
    vegetationCount: buildings.vegetation.length,
    heightQuality,
    sources: [buildings.source, terrain.source],
    failures: [...buildings.failures, ...terrain.failures],
    timingsMs: { buildings: buildingsMs, terrain: terrainMs, total: now() - t0 },
  });
}
