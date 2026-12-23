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
  type BuildingCandidate,
  type DataQualityResult,
  type Failure,
  type HeightQuality,
  type Result,
  type Scene,
  type TerrainRef,
  type VegetationObstacle,
} from "@opensun/data-model";
import { DEFAULT_ENDPOINT, fetchOverpass, parseOverpassCandidates } from "@opensun/provider-osm";
import { parseOvertureBuildings } from "@opensun/provider-overture";
import { parseCityJson } from "@opensun/provider-cityjson";
import { TERRARIUM_SOURCE, loadElevationGridWithFallback, type DemSource } from "@opensun/terrain";
import { conflateBuildings, type ConflateMetrics, type ConflateOptions } from "./conflate.js";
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
  /**
   * Extra building providers, merged with OSM through the same conflation
   * stage. Each is already-fetched raw data, because how it is obtained
   * differs wildly per provider (Overture is a bulk parquet extract, CityJSON
   * is a file the user supplies) and none of it belongs in this seam.
   */
  readonly overtureBuildings?: unknown;
  readonly cityJsonDocument?: unknown;
  /** DEM sources tried in order; the first that yields a grid wins. */
  readonly demSources?: readonly DemSource[];
  readonly conflate?: ConflateOptions;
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
  /** Provenance of the DEM actually used. Absent when no DEM loaded. */
  readonly terrainRef?: TerrainRef;
  readonly terrainQuality?: DataQualityResult;
  /** Diagnostics only: candidate counts, dedup matches, conflicts, height methods. */
  readonly metrics: ConflateMetrics;
  /** Buildings whose providers disagreed about a field. A subset of `scene.buildings`. */
  readonly conflictCount: number;
  /** Features rejected as malformed, per provider. Diagnostic. */
  readonly rejectedByProvider: Readonly<Record<string, number>>;
  /** Non-fatal: malformed features, DEM holes, provider outages. Never empty-by-omission. */
  readonly failures: readonly Failure[];
  readonly timingsMs: { readonly buildings: number; readonly terrain: number; readonly total: number };
};

const DEFAULT_DEM_ZOOM = 14;
const BUILDINGS_LABEL = "OpenStreetMap via Overpass";
const BUILDINGS_LICENCE = "ODbL 1.0 — © OpenStreetMap contributors";
const OVERTURE_LABEL = "Overture Maps buildings";
const OVERTURE_URL = "https://docs.overturemaps.org/schema/reference/buildings/building/";
// Buildings-theme data is OSM-derived, so BOTH credits are mandatory, not one.
const OVERTURE_LICENCE =
  "ODbL 1.0 — Overture Maps Foundation, overturemaps.org; © OpenStreetMap contributors";
const CITYJSON_LABEL = "CityJSON / LoD2 document";
const CITYJSON_URL = "https://www.cityjson.org/specs/";
// The FORMAT carries no data terms; the document's own dataset does. Whatever
// the file declares is surfaced; nothing is assumed on its behalf.
const CITYJSON_LICENCE = "Per-dataset: see the document's own metadata";

function bboxError(b: SceneLoadRequest["bbox"]): string | undefined {
  for (const [k, v] of Object.entries(b)) if (!Number.isFinite(v)) return `bbox.${k} is not finite`;
  if (b.south < -90 || b.north > 90 || b.south >= b.north) return "bbox latitudes out of order or range";
  if (b.west < -180 || b.east > 180 || b.west >= b.east) return "bbox longitudes out of order or range";
  return undefined;
}

const ZERO_HEIGHT_QUALITY: Readonly<Record<HeightQuality, number>> = {
  surveyed: 0,
  explicit: 0,
  derived: 0,
  levels: 0,
  inferred: 0,
  default: 0,
};

type CandidateHalf = {
  readonly candidates: readonly BuildingCandidate[];
  readonly vegetation: readonly VegetationObstacle[];
  readonly sources: readonly SourceInfo[];
  readonly failures: readonly Failure[];
};

const EMPTY_HALF: CandidateHalf = { candidates: [], vegetation: [], sources: [], failures: [] };

/**
 * OSM over Overpass. A network or parse failure here yields zero candidates and
 * a "failed" source, never a rejected load: another provider may still have
 * covered the same ground, and reporting the outage is the honest outcome.
 */
async function loadOsm(r: SceneLoadRequest): Promise<CandidateHalf> {
  const endpoint = r.overpassEndpoint ?? DEFAULT_ENDPOINT;
  const info = (status: SourceInfo["status"], detail?: string): SourceInfo => ({
    kind: "buildings",
    label: BUILDINGS_LABEL,
    url: endpoint,
    licence: BUILDINGS_LICENCE,
    status,
    ...(detail === undefined ? {} : { detail }),
  });
  const raw = await fetchOverpass({
    bbox: r.bbox,
    fetchImpl: r.fetchImpl,
    endpoint,
    ...(r.timeoutMs === undefined ? {} : { timeoutMs: r.timeoutMs }),
  });
  if (!raw.ok) {
    return { ...EMPTY_HALF, sources: [info("failed", raw.failure.detail)], failures: [raw.failure] };
  }
  const parsed = parseOverpassCandidates(raw.value);
  if (!parsed.ok) {
    return { ...EMPTY_HALF, sources: [info("failed", parsed.failure.detail)], failures: [parsed.failure] };
  }
  return {
    candidates: parsed.value.candidates,
    vegetation: parsed.value.vegetation,
    sources: [info("loaded")],
    failures: parsed.value.failures,
  };
}

/**
 * Overture and CityJSON take already-fetched data: how it is obtained differs
 * wildly per provider and none of it belongs in this seam. Both are optional,
 * and a malformed document degrades to a failed source rather than taking the
 * whole load down with it.
 */
function loadStaticProvider(
  raw: unknown,
  info: Omit<SourceInfo, "status" | "detail">,
  parse: (input: unknown) => Result<{ candidates: BuildingCandidate[]; failures: Failure[] }>,
): CandidateHalf {
  if (raw === undefined) return EMPTY_HALF;
  const parsed = parse(raw);
  if (!parsed.ok) {
    return {
      ...EMPTY_HALF,
      sources: [{ ...info, status: "failed", detail: parsed.failure.detail }],
      failures: [parsed.failure],
    };
  }
  return {
    candidates: parsed.value.candidates,
    vegetation: [],
    sources: [{ ...info, status: "loaded" }],
    failures: parsed.value.failures,
  };
}

/** Malformed-feature count for one provider. Diagnostic only (AGENTS.md: metrics are not gates). */
function countRejections(provider: string, failures: readonly Failure[]): Record<string, number> {
  const n = failures.filter((f) => f.kind === "malformed-input").length;
  return n === 0 ? {} : { [provider]: n };
}

type TerrainHalf = {
  readonly terrain?: TerrainInput;
  readonly terrainRef?: TerrainRef;
  readonly quality?: DataQualityResult;
  /** The DEM source that answered, or the first configured one when none did. */
  readonly providerId: string;
  readonly source: SourceInfo;
  readonly failures: readonly Failure[];
};

/**
 * DEM load across an ordered source list. Selection is list order, first
 * success — deterministic, no scoring and no racing — and the resulting
 * `TerrainRef` states the model (DTM/DSM/unknown), dataset and the ACTUAL
 * ground resolution at this zoom and latitude, not the nominal figure.
 */
async function loadTerrain(r: SceneLoadRequest): Promise<TerrainHalf> {
  const sources = r.demSources ?? [TERRARIUM_SOURCE];
  const primary = sources[0] ?? TERRARIUM_SOURCE;
  const url = primary.urlTemplate;
  const licence = `Mixed per source tile; see ${primary.attributionUrl}`;
  const info = (status: SourceInfo["status"], detail?: string): SourceInfo => ({
    kind: "terrain",
    label: primary.label,
    url,
    licence,
    status,
    ...(detail === undefined ? {} : { detail }),
  });

  if (r.decodeImage === undefined) {
    return { providerId: primary.id, source: info("absent", "no image decoder supplied: DEM not requested"), failures: [] };
  }
  const loaded = await loadElevationGridWithFallback({
    bbox: r.bbox,
    zoom: r.demZoom ?? DEFAULT_DEM_ZOOM,
    fetchImpl: r.fetchImpl,
    decodeImage: r.decodeImage,
    sources,
    ...(r.timeoutMs === undefined ? {} : { timeoutMs: r.timeoutMs }),
  });
  if (!loaded.ok) {
    return { providerId: primary.id, source: info("failed", loaded.failure.detail), failures: [loaded.failure] };
  }

  const used = loaded.value.source;
  const partial = loaded.value.loadedTiles < loaded.value.requestedTiles;
  const fellBack = used.id !== primary.id;
  const detail = [
    fellBack ? `fell back to ${used.label}` : undefined,
    partial ? `${loaded.value.loadedTiles}/${loaded.value.requestedTiles} tiles loaded` : undefined,
  ]
    .filter((x) => x !== undefined)
    .join("; ");

  return {
    // No maxDistanceMetres: `marchTerrainHorizon`'s 20 km default applies, and
    // the march reports an honest `truncation` limitation if it walks off the
    // loaded DEM tiles before reaching it — never a silent "no obstruction".
    providerId: used.id,
    terrain: { grid: loaded.value.grid },
    terrainRef: loaded.value.terrainRef,
    quality: loaded.value.quality,
    source: {
      ...info("loaded", detail === "" ? undefined : detail),
      label: used.label,
      url: used.urlTemplate,
      licence: `Mixed per source tile; see ${used.attributionUrl}`,
    },
    failures: loaded.value.failures,
  };
}

/**
 * Buildings and terrain load INDEPENDENTLY, and each building provider is
 * independent of the others: one failing never fails the rest. Every provider
 * that answered contributes candidates, conflation turns them into one
 * building per real-world building, and the provenance of everything that
 * happened travels out in `sources`, `metrics` and `failures`.
 */
export async function loadScene(r: SceneLoadRequest): Promise<Result<LoadedScene>> {
  const invalidBBox = bboxError(r.bbox);
  if (invalidBBox !== undefined) return err({ kind: "malformed-input", detail: invalidBBox });

  const t0 = now();
  const timeBuildings = now();
  const buildingsPromise = Promise.all([
    loadOsm(r).then((half) => ({ provider: "osm", half })),
    Promise.resolve({
      provider: "overture",
      half: loadStaticProvider(
        r.overtureBuildings,
        { kind: "buildings", label: OVERTURE_LABEL, url: OVERTURE_URL, licence: OVERTURE_LICENCE },
        parseOvertureBuildings,
      ),
    }),
    Promise.resolve({
      provider: "cityjson",
      half: loadStaticProvider(
        r.cityJsonDocument,
        { kind: "buildings", label: CITYJSON_LABEL, url: CITYJSON_URL, licence: CITYJSON_LICENCE },
        parseCityJson,
      ),
    }),
  ]).then((halves) => ({ halves, ms: now() - timeBuildings }));
  const timeTerrain = now();
  const terrainPromise = loadTerrain(r).then((half) => ({ half, ms: now() - timeTerrain }));
  const [{ halves, ms: buildingsMs }, { half: terrain, ms: terrainMs }] = await Promise.all([
    buildingsPromise,
    terrainPromise,
  ]);

  const candidates = halves.flatMap((h) => h.half.candidates);
  const vegetation = halves.flatMap((h) => h.half.vegetation);
  const providerSources = halves.flatMap((h) => h.half.sources);
  const providerFailures = halves.flatMap((h) => h.half.failures);

  // Scene origin: bbox centre. A stable, request-derived anchor for the local
  // ENU frame; it need not be the observer's exact point. Conflation projects
  // footprints into this frame, so it must be fixed before conflating.
  const origin = { lon: (r.bbox.west + r.bbox.east) / 2, lat: (r.bbox.south + r.bbox.north) / 2 };
  const conflated = conflateBuildings(origin, candidates, r.conflate ?? {});

  const heightQuality: Record<HeightQuality, number> = { ...ZERO_HEIGHT_QUALITY };
  for (const b of conflated.buildings) heightQuality[b.heightQuality]++;

  const scene: Scene = {
    origin,
    buildings: conflated.buildings,
    vegetation,
    ...(terrain.terrainRef === undefined ? {} : { terrain: terrain.terrainRef }),
  };

  return ok({
    scene,
    ...(terrain.terrain === undefined ? {} : { terrain: terrain.terrain }),
    ...(terrain.terrainRef === undefined ? {} : { terrainRef: terrain.terrainRef }),
    ...(terrain.quality === undefined ? {} : { terrainQuality: terrain.quality }),
    buildingCount: conflated.buildings.length,
    vegetationCount: vegetation.length,
    heightQuality,
    metrics: conflated.metrics,
    conflictCount: conflated.metrics.conflicts,
    // Every provider that answered — buildings AND the DEM — so a rejected record is
    // always attributed to the source that produced it. A DEM that failed outright counts
    // under the FIRST configured source, the only one this request names.
    rejectedByProvider: Object.assign(
      {},
      ...halves.map((h) => countRejections(h.provider, h.half.failures)),
      countRejections(terrain.providerId, terrain.failures),
    ),
    sources: [...providerSources, terrain.source],
    failures: [...providerFailures, ...terrain.failures],
    timingsMs: { buildings: buildingsMs, terrain: terrainMs, total: now() - t0 },
  });
}
