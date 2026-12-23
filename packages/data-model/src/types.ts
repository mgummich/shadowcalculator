// Canonical world model. See docs/DATA_MODEL.md.
// Units: metres, radians, UTC epoch ms. WGS84 degrees only in `Position`/`SceneOrigin`.

import type {
  BuildingQuality,
  DataQualityResult,
  DataSourceRef,
  HeightMethod,
  RoofResult,
  SourceConflict,
  VegetationQuality,
} from "./quality.js";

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
/**
 * LEGACY height tier (Phase 1). Superseded by `BuildingQuality.height.level` +
 * `HeightMethod`; kept because every Phase 1 consumer reads it and it is the
 * only quality signal a hand-built scene has. One tier per `HeightMethod` the
 * pipeline can emit, so the two never disagree about the same value:
 * surveyed <- authoritative-lod, explicit <- explicit-tag,
 * derived <- geometry-derived, levels <- levels,
 * inferred <- type-inference, default <- fallback-constant.
 */
export type HeightQuality = "surveyed" | "explicit" | "derived" | "levels" | "inferred" | "default";

export interface BuildingObstacle {
  id: string;
  footprint: Polygon | MultiPolygon;
  /** Metres above ground at the footprint. */
  baseHeight: number;
  /** Metres above ground; > baseHeight. */
  roofHeight: number;
  heightQuality: HeightQuality;
  source: Source;
  /**
   * Per-dimension quality. Optional: a hand-built scene (reference fixtures,
   * synthetic verify scenes) states `heightQuality` and nothing more. Anything
   * that came through the provider pipeline carries it.
   */
  quality?: BuildingQuality;
  /** How the height was obtained, when it came through the provider pipeline. */
  heightMethod?: HeightMethod;
  /** Roof metadata. The engine still extrudes a flat prism; this records what was known. */
  roof?: RoofResult;
  /** Fields where providers disagreed. Recorded, never averaged away. */
  conflicts?: readonly SourceConflict[];
  /** Every candidate deduplicated into this building, selected one included. */
  mergedFrom?: readonly DataSourceRef[];
}

/** What kind of green thing this is. Drives the default transmission and phenology. */
export type VegetationKind = "tree" | "tree_row" | "hedge" | "wood";

/** Foliage type; needleleaved canopies stay dense year-round. */
export type LeafType = "broadleaved" | "needleleaved" | "mixed" | "unknown";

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
  kind?: VegetationKind;
  /** Metres, when the source stated it (OSM `diameter_crown`). */
  crownDiameterMetres?: number;
  leafType?: LeafType;
  /** Per-dimension quality. Optional for the same reason as on buildings. */
  quality?: VegetationQuality;
}

/** Anchor for the local ENU metric frame, WGS84 degrees. */
export interface SceneOrigin {
  lon: number;
  lat: number;
}

/**
 * Surface model the DEM represents. This is scientifically load-bearing: a DSM
 * already contains buildings and vegetation, so combining one with separate
 * building obstacles double-counts them. A consumer that cannot tell the two
 * apart cannot avoid that error, so the field is mandatory.
 */
export type TerrainModel = "DTM" | "DSM" | "unknown";

/** Identifies the DEM used for ground elevation; the samples live in `terrain`. */
export interface TerrainRef {
  provider: string;
  datasetId: string;
  resolutionMetres: number;
  model: TerrainModel;
  /** e.g. "EGM96", "WGS84 ellipsoid". Absent when the dataset does not state it. */
  verticalDatum?: string;
  version?: string;
  quality?: DataQualityResult;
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
