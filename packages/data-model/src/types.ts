// Canonical world model. See docs/DATA_MODEL.md.
// Units: metres, radians, UTC epoch ms. WGS84 degrees only in `Position`/`SceneOrigin`.

/** GeoJSON position: [lon, lat] or [lon, lat, altitudeMetres], WGS84 degrees. */
export type Position = readonly number[];

export interface Point {
  type: "Point";
  coordinates: Position;
}
export interface LineString {
  type: "LineString";
  coordinates: readonly Position[];
}
/** Rings: outer first, then holes. Each ring is closed and has >= 4 positions. */
export interface Polygon {
  type: "Polygon";
  coordinates: readonly (readonly Position[])[];
}
export interface MultiPolygon {
  type: "MultiPolygon";
  coordinates: readonly (readonly (readonly Position[])[])[];
}
export type Geometry = Point | LineString | Polygon | MultiPolygon;

/** Provenance. Travels to the UI with every obstacle; never dropped. */
export interface Source {
  provider: string;
  sourceId: string;
}

/**
 * How the height was obtained, best to worst. Never upgrade a value.
 * surveyed: measured/authoritative dataset (LiDAR, cadastre).
 * explicit: external data stated the height directly (e.g. OSM `height`).
 * levels:   derived from a storey count times an assumed storey height.
 * inferred: derived from unrelated attributes (building type, area, neighbours).
 * default:  a blanket fallback constant; carries no information about this object.
 */
export type HeightQuality = "surveyed" | "explicit" | "levels" | "inferred" | "default";

export interface BuildingObstacle {
  id: string;
  footprint: Polygon | MultiPolygon;
  /** Metres above ground at the footprint. */
  baseHeight: number;
  /** Metres above ground; > baseHeight. */
  roofHeight: number;
  heightQuality: HeightQuality;
  source: Source;
}

export interface VegetationObstacle {
  id: string;
  geometry: Geometry;
  baseHeight: number;
  topHeight: number;
  /** Fraction of the direct beam passing through the canopy, 0..1. */
  transmission: { direct: number };
  /** Day-of-year 1..366, inclusive. leafOnEnd may be < leafOnStart (wraps the year). */
  phenology?: { leafOnStart?: number; leafOnEnd?: number };
  source: Source;
}

/** Anchor for the local ENU metric frame, WGS84 degrees. */
export interface SceneOrigin {
  lon: number;
  lat: number;
}

/** Identifies the DEM used for ground elevation; the samples live in `terrain`. */
export interface TerrainRef {
  provider: string;
  datasetId: string;
  resolutionMetres: number;
}

export interface Scene {
  origin: SceneOrigin;
  buildings: readonly BuildingObstacle[];
  vegetation: readonly VegetationObstacle[];
  terrain?: TerrainRef;
}

export type Failure =
  | { kind: "malformed-input"; detail: string; source?: string }
  | { kind: "provider-unavailable"; detail: string; provider: string }
  | { kind: "unsupported-capability"; detail: string }
  | {
      kind: "data-limitation";
      detail: string;
      /**
       * Set only for a terrain-march truncation (see `@opensun/terrain`'s
       * `TerrainHorizon.truncation`): the distance actually marched and the
       * distance requested, as numbers, so a caller collapsing many
       * per-azimuth truncations into one summary line never has to parse
       * them back out of `detail`.
       */
      marchedMetres?: number;
      maxDistanceMetres?: number;
    };

export type Result<T> = { ok: true; value: T } | { ok: false; failure: Failure };

export const ok = <T>(value: T): Result<T> => ({ ok: true, value });
export const err = <T = never>(failure: Failure): Result<T> => ({ ok: false, failure });
