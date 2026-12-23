// Data quality and provenance. See docs/DATA_MODEL.md.
//
// Quality dimensions are kept SEPARATE on purpose: a building may have an
// authoritative footprint and a guessed height, and collapsing that into one
// score destroys the only information a user needs to judge the answer.
// There is deliberately no global confidence number anywhere in this model.

/** How well a single value is known, best to worst. Never upgraded downstream. */
export type DataQualityLevel =
  | "authoritative"
  | "explicit"
  | "derived"
  | "inferred"
  | "default"
  | "unknown";

/** A named limitation. Present issues are normal; `issues.length > 0` is not a failure. */
export type DataQualityIssue =
  | "missing-height"
  | "inferred-height"
  | "default-height"
  | "coarse-terrain"
  | "unknown-roof"
  | "incomplete-vegetation"
  | "stale-source"
  | "provider-conflict"
  | "approximate-transmission";

/** Where a value came from. `provider` is the package's provider id, e.g. "osm". */
export interface DataSourceRef {
  provider: string;
  sourceId?: string;
  dataset?: string;
  version?: string;
}

/**
 * Quality of ONE value. `assumptions` holds human-readable statements of what
 * was assumed to produce the value ("3.0 m per storey"), never a restatement
 * of `level`.
 */
export interface DataQualityResult {
  level: DataQualityLevel;
  issues: readonly DataQualityIssue[];
  sources: readonly DataSourceRef[];
  assumptions: readonly string[];
}

/**
 * How a height was obtained. This is the method, `DataQualityResult.level` is
 * how much to trust it; they are separate because two providers can reach the
 * same level by different methods and the UI must be able to say which.
 *
 * authoritative-lod: from a surveyed/cadastral 3D model (CityJSON LoD2, LiDAR).
 * explicit-tag:      the source stated a height directly (OSM `height`).
 * geometry-derived:  computed from the source's own 3D geometry.
 * levels:            storey count times an assumed storey height.
 * type-inference:    guessed from an unrelated attribute (building type).
 * fallback-constant: a blanket constant; says nothing about this object.
 */
export type HeightMethod =
  | "authoritative-lod"
  | "explicit-tag"
  | "geometry-derived"
  | "levels"
  | "type-inference"
  | "fallback-constant";

/** Ordering used by provider selection. Higher wins. Documented in docs/DATA_MODEL.md. */
export const HEIGHT_METHOD_RANK: Readonly<Record<HeightMethod, number>> = {
  "authoritative-lod": 5,
  "explicit-tag": 4,
  "geometry-derived": 3,
  levels: 2,
  "type-inference": 1,
  "fallback-constant": 0,
};

/** The quality level a method can justify. A provider may not claim more. */
export const HEIGHT_METHOD_LEVEL: Readonly<Record<HeightMethod, DataQualityLevel>> = {
  "authoritative-lod": "authoritative",
  "explicit-tag": "explicit",
  "geometry-derived": "derived",
  levels: "derived",
  "type-inference": "inferred",
  "fallback-constant": "default",
};

/** A derived height with its method and provenance. Metres above ground. */
export interface HeightResult {
  value: number;
  method: HeightMethod;
  quality: DataQualityResult;
}

export type RoofShape =
  | "flat"
  | "gabled"
  | "hipped"
  | "pyramidal"
  | "skillion"
  | "dome"
  | "other"
  | "unknown";

/**
 * The roof shape names a provider may state, as an exhaustive map so the list
 * cannot drift from the union above: adding a `RoofShape` member without
 * listing it here is a compile error. Shared by every provider that parses a
 * roof-shape tag. A tag naming one of these is kept as-is (a source that says
 * `"unknown"` really did say unknown, and `"other"` is a real but uncatalogued
 * shape — neither is the same as saying nothing); a tag naming none of them
 * becomes `"other"`.
 */
const ROOF_SHAPE_NAMES: Readonly<Record<RoofShape, true>> = {
  flat: true,
  gabled: true,
  hipped: true,
  pyramidal: true,
  skillion: true,
  dome: true,
  other: true,
  unknown: true,
};

export const isRoofShape = (raw: string): raw is RoofShape =>
  Object.hasOwn(ROOF_SHAPE_NAMES, raw);

/**
 * What is known about the roof. `ridgeHeight` is metres above ground at the
 * highest point; it is >= the building's `roofHeight` (the eaves/top of walls)
 * when both are known. No 3D roof surface is stored: the CPU engine extrudes
 * prisms, so a roof that is not a flat slab is recorded as metadata and its
 * limitation is surfaced, never silently flattened without saying so.
 */
export interface RoofResult {
  shape: RoofShape;
  ridgeHeight?: number;
  quality: DataQualityResult;
}

/** Quality per independent dimension of a building. Never collapsed to one number. */
export interface BuildingQuality {
  footprint: DataQualityResult;
  height: DataQualityResult;
  roof?: DataQualityResult;
}

/** Quality per independent dimension of a vegetation obstacle. */
export interface VegetationQuality {
  geometry: DataQualityResult;
  height: DataQualityResult;
  transmission: DataQualityResult;
}

/**
 * Two or more candidates disagreed about one field. Recorded, never averaged.
 * `reason` names the policy clause that decided it, so the decision is
 * explainable without rerunning selection.
 */
export interface SourceConflict {
  field: "footprint" | "height" | "roof";
  reason: string;
  selected: DataSourceRef;
  alternatives: readonly { source: DataSourceRef; value: string }[];
}

export const dataQuality = (
  level: DataQualityLevel,
  source: DataSourceRef,
  issues: readonly DataQualityIssue[] = [],
  assumptions: readonly string[] = [],
): DataQualityResult => ({ level, issues, sources: [source], assumptions });
