// Building height/roof resolution. THE ONE place OSM height tags are read.
// `parseOverpassJson` (legacy obstacles) and `parseOverpassCandidates` both
// call `resolveBuildingHeight`; only the caller decides what happens when OSM
// states nothing (legacy applies the fallback constant here-and-now, the
// candidate path leaves `height` absent for the selection stage to decide).

import {
  HEIGHT_METHOD_LEVEL,
  isRoofShape,
  type BuildingCandidate,
  type DataQualityIssue,
  type DataQualityResult,
  type HeightMethod,
  type HeightQuality,
  type HeightResult,
  type MultiPolygon,
  type Polygon,
  type RoofResult,
  type RoofShape,
} from "@opensun/data-model";
import { parseLengthMetres } from "./length.js";

export const PROVIDER = "osm";

export interface OsmParseOptions {
  /** Metres per storey for `building:levels`. Default 3.0 (OSM wiki's own rule of thumb). */
  floorHeightMetres?: number;
  /** Blanket fallback when a building says nothing about its height. Default 8 m. */
  defaultBuildingHeightMetres?: number;
}

// ---------------------------------------------------------------------------
// Assumed constants. All of these are assumptions, not measurements; they are
// only ever emitted with method "type-inference" or "fallback-constant".
// ---------------------------------------------------------------------------

const DEFAULT_FLOOR_HEIGHT_M = 3.0;
const DEFAULT_BUILDING_HEIGHT_M = 8.0;

/** Typical heights by building type. Assumption; emitted as "type-inference". */
const BUILDING_TYPE_HEIGHT_M: Readonly<Record<string, number>> = {
  house: 6,
  detached: 6,
  semidetached_house: 6,
  terrace: 8,
  bungalow: 4,
  garage: 2.5,
  garages: 2.5,
  shed: 2.5,
  hut: 2.5,
  carport: 2.5,
  roof: 3,
  apartments: 12,
  residential: 9,
  office: 15,
  commercial: 9,
  retail: 6,
  supermarket: 6,
  industrial: 8,
  warehouse: 9,
  school: 9,
  university: 12,
  hospital: 20,
  church: 15,
  cathedral: 25,
  chapel: 8,
  barn: 7,
  greenhouse: 4,
};

export type Tags = Record<string, string>;

/** Length tag lookup that distinguishes "absent" from "present but nonsense". */
export type TagLength = { state: "absent" } | { state: "ok"; metres: number } | { state: "bad"; raw: string };

export function tagLength(tags: Tags, key: string): TagLength {
  const raw = tags[key];
  if (raw === undefined || raw.trim() === "") return { state: "absent" };
  const metres = parseLengthMetres(raw);
  if (metres === undefined || metres < 0) return { state: "bad", raw };
  return { state: "ok", metres };
}

/**
 * Storey count. Only a plain decimal is accepted: bare Number() would read
 * "0x10" as 16 and "1e3" as 1000, i.e. invented storey counts wearing the
 * "levels" quality label. Negative counts are legal only for basement levels.
 */
const DECIMAL = /^\d+(?:\.\d+)?$/;
const SIGNED_DECIMAL = /^-?\d+(?:\.\d+)?$/;

function tagLevels(tags: Tags, key: string, allowNegative = false): TagLength {
  const raw = tags[key];
  if (raw === undefined || raw.trim() === "") return { state: "absent" };
  const text = raw.trim();
  if (!(allowNegative ? SIGNED_DECIMAL : DECIMAL).test(text)) return { state: "bad", raw };
  const n = Number(text);
  if (!Number.isFinite(n)) return { state: "bad", raw };
  return { state: "ok", metres: n };
}

export interface ResolvedTop {
  metres: number;
  method: HeightMethod;
  assumptions: string[];
}

export interface ResolvedBuildingHeight {
  baseHeight: number;
  /** Absent when OSM states nothing about the height. */
  top?: ResolvedTop;
}

type StatedTop = { state: "absent" } | { state: "bad"; reason: string } | { state: "ok"; top: ResolvedTop };

/**
 * What OSM states directly, in order:
 *   height / building:height -> explicit-tag
 *   building:levels          -> levels
 *   building type table      -> type-inference
 * "authoritative-lod" is never emitted: no OSM tag claims survey provenance
 * for a height (source=survey describes the mapper's visit, not a measured
 * height), so upgrading to it would present inferred data as surveyed.
 * A tag that is present but unparseable is an error, not a reason to fall
 * through to the next rule.
 */
function resolveStatedTop(tags: Tags, floor: number): StatedTop {
  for (const key of ["height", "building:height"] as const) {
    const t = tagLength(tags, key);
    if (t.state === "bad") return { state: "bad", reason: `${key}="${t.raw}" is not a length` };
    if (t.state === "ok") return { state: "ok", top: { metres: t.metres, method: "explicit-tag", assumptions: [] } };
  }

  const levels = tagLevels(tags, "building:levels");
  if (levels.state === "bad") return { state: "bad", reason: `building:levels="${levels.raw}" is not a number` };
  if (levels.state === "ok") {
    const raw = (tags["building:levels"] ?? "").trim();
    return {
      state: "ok",
      top: {
        metres: levels.metres * floor,
        method: "levels",
        assumptions: [`${floor} m per storey (building:levels=${raw})`],
      },
    };
  }

  const type = tags["building"] ?? tags["building:part"];
  // Own-property only: tag values like "constructor" must not hit Object.prototype.
  const inferred = type !== undefined && Object.hasOwn(BUILDING_TYPE_HEIGHT_M, type) ? BUILDING_TYPE_HEIGHT_M[type] : undefined;
  if (inferred !== undefined)
    return {
      state: "ok",
      top: {
        metres: inferred,
        method: "type-inference",
        assumptions: [`typical height for building=${type} (${inferred} m)`],
      },
    };

  return { state: "absent" };
}

/** The fallback constant, applied only by callers that must always produce a height. */
export function fallbackTop(tags: Tags, options: OsmParseOptions = {}): ResolvedTop {
  const metres = options.defaultBuildingHeightMetres ?? DEFAULT_BUILDING_HEIGHT_M;
  const type = tags["building"] ?? tags["building:part"] ?? "yes";
  return {
    metres,
    method: "fallback-constant",
    assumptions: [`blanket ${metres} m default for building=${type}`],
  };
}

/**
 * Validates a resolved top against the base height. Exported for callers that
 * build their own top (the fallback in `parse.ts`).
 */
export function validateTop(top: ResolvedTop, baseHeight: number): string | undefined {
  return top.metres <= baseHeight ? `roof height ${top.metres} m is not above base height ${baseHeight} m` : undefined;
}

/**
 * Base height plus, when OSM states one, the top. Never applies the fallback
 * constant — a provider must not compete with its own guess against another
 * provider's measurement; that happens once, at selection.
 */
export function resolveBuildingHeight(
  tags: Tags,
  options: OsmParseOptions = {},
): { ok: true; value: ResolvedBuildingHeight } | { ok: false; reason: string } {
  const floor = options.floorHeightMetres ?? DEFAULT_FLOOR_HEIGHT_M;

  // Base height: min_height, else building:min_level x floor height, else ground.
  let baseHeight = 0;
  const minHeight = tagLength(tags, "min_height");
  if (minHeight.state === "bad") return { ok: false, reason: `min_height="${minHeight.raw}" is not a length` };
  if (minHeight.state === "ok") baseHeight = minHeight.metres;
  else {
    const minLevel = tagLevels(tags, "building:min_level", true);
    if (minLevel.state === "bad")
      return { ok: false, reason: `building:min_level="${minLevel.raw}" is not a number` };
    if (minLevel.state === "ok") baseHeight = minLevel.metres * floor;
  }

  const stated = resolveStatedTop(tags, floor);
  if (stated.state === "bad") return { ok: false, reason: stated.reason };
  if (stated.state === "absent") return { ok: true, value: { baseHeight } };

  const err = validateTop(stated.top, baseHeight);
  if (err !== undefined) return { ok: false, reason: err };
  return { ok: true, value: { baseHeight, top: stated.top } };
}

/** Legacy `HeightQuality` for the obstacle path. One value per `HeightMethod` OSM ever emits. */
export function legacyHeightQuality(method: HeightMethod): HeightQuality {
  switch (method) {
    case "explicit-tag":
      return "explicit";
    case "levels":
      return "levels";
    case "type-inference":
      return "inferred";
    case "fallback-constant":
      return "default";
    default:
      // authoritative-lod / geometry-derived: OSM never produces these.
      return "inferred";
  }
}

/** Candidate-path `HeightResult`. `quality.level` is always `HEIGHT_METHOD_LEVEL[method]`, never hand-picked. */
function buildHeightResult(top: ResolvedTop, sourceId: string): HeightResult {
  const issues: DataQualityIssue[] =
    top.method === "type-inference" ? ["inferred-height"] : top.method === "fallback-constant" ? ["default-height"] : [];
  return {
    value: top.metres,
    method: top.method,
    quality: {
      level: HEIGHT_METHOD_LEVEL[top.method],
      issues,
      sources: [{ provider: PROVIDER, sourceId }],
      assumptions: top.assumptions,
    },
  };
}

/** A stated roof shape, or "other" for a tag this union does not name. */
function mapRoofShape(raw: string): RoofShape {
  return isRoofShape(raw) ? raw : "other";
}

/**
 * Roof metadata from `roof:shape`/`roof:height`. Always returned (every
 * building has *some* roof), with `shape: "unknown"` and issue "unknown-roof"
 * whenever no usable shape is stated — documented choice over omitting the
 * field, so consumers can rely on `roof` always being present on a candidate.
 *
 * `roof:height` is read as an ABSOLUTE ridge elevation and recorded only when it
 * sits above the building's own height. OSM defines the tag as the roof's own
 * extent (eaves to ridge) but leaves the building `height` datum (walls vs
 * ridge) undefined, so a value at or below the stated height fits neither
 * reading and is not turned into a number. When it IS recorded, the
 * interpretation is stated in `assumptions`: it is an assumption, not a
 * measurement. `roof:height` that fails to parse is ignored, not fatal: only
 * the building height itself is load-bearing enough to fail the whole feature.
 */
function buildRoofResult(tags: Tags, sourceId: string, buildingHeightMetres: number | undefined): RoofResult {
  const shapeTag = tags["roof:shape"];
  const shape: RoofShape = shapeTag === undefined ? "unknown" : mapRoofShape(shapeTag);
  const roofHeight = tagLength(tags, "roof:height");
  const ridgeHeight =
    roofHeight.state === "ok" && buildingHeightMetres !== undefined && roofHeight.metres > buildingHeightMetres
      ? roofHeight.metres
      : undefined;
  const level: DataQualityResult["level"] = shapeTag === undefined ? "unknown" : "explicit";
  const issues: DataQualityIssue[] = shape === "unknown" ? ["unknown-roof"] : [];
  const assumptions =
    ridgeHeight === undefined
      ? []
      : ["roof:height read as an absolute ridge elevation; OSM states neither that tag's datum nor the building height's"];
  return {
    shape,
    ...(ridgeHeight !== undefined ? { ridgeHeight } : {}),
    quality: { level, issues, sources: [{ provider: PROVIDER, sourceId }], assumptions },
  };
}

/**
 * The full candidate: height absent when OSM says nothing, roof always
 * present, footprint quality "explicit" (OSM states the geometry).
 *
 * crossRefs: OSM has no reliable cross-dataset id tag worth mining here
 * (ref:* and wikidata identify unrelated things, not building ids in other
 * providers' schemas), so none are emitted.
 */
export function buildBuildingCandidate(
  id: string,
  tags: Tags,
  footprint: Polygon | MultiPolygon,
  resolved: ResolvedBuildingHeight,
): BuildingCandidate {
  const height = resolved.top ? buildHeightResult(resolved.top, id) : undefined;
  const roof = buildRoofResult(tags, id, height?.value);
  const isPart = tags["building:part"] !== undefined && tags["building:part"] !== "no";
  const source = { provider: PROVIDER, sourceId: id };
  return {
    candidateId: `${PROVIDER}:${id}`,
    footprint,
    footprintQuality: { level: "explicit", issues: [], sources: [source], assumptions: [] },
    baseHeight: resolved.baseHeight,
    ...(height ? { height } : {}),
    roof,
    source,
    isPart,
  };
}
