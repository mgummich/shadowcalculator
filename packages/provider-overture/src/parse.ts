// Overture Maps buildings theme -> BuildingCandidate[]. Pure: no network, no
// disk, deterministic. Per AGENTS.md "Validation Ownership" this package is
// the trust boundary for Overture data: every field is checked here and
// never revalidated downstream.
//
// Accepts two shapes real Overture data arrives in:
//   - a GeoJSON FeatureCollection of building features
//   - a bare array of Overture building rows (the GeoParquet-to-JSON shape,
//     where geometry is a GeoJSON geometry object and attributes sit either
//     top-level on the row or nested under `properties`)
// Both are normalized to one {id, geometry, attrs} shape before parsing, so
// the rest of this module doesn't care which shape a record came from.
//
// Every record is independent: one bad record yields one Failure and the
// batch continues. The container itself must be recognisable (object/array
// of the right shape) or the whole call fails with "malformed-input".
//
// Roof handling (documented per the task, since the contract leaves this a
// choice): `roof_shape` present -> mapped to a known RoofShape (unmapped
// enum values become "other", which is a known-but-uncatalogued shape, not
// an unknown one). `roof_shape` absent:
//   - `roof_height` also absent -> no `roof` object at all: Overture said
//     nothing about the roof, so nothing is asserted.
//   - `roof_height` present -> `shape: "unknown"` with issue "unknown-roof",
//     since a ridge height with no shape is still a fact worth keeping.
//
// NO FALLBACK HEIGHT: if a record states neither `height` nor `num_floors`,
// the candidate is emitted with `height` absent. The blanket fallback
// constant is applied exactly once, at selection time, by a later stage.

import {
  err,
  ok,
  HEIGHT_METHOD_LEVEL,
  isRoofShape,
  type BuildingCandidate,
  type CrossRef,
  type DataQualityResult,
  type DataSourceRef,
  type Failure,
  type HeightMethod,
  type HeightResult,
  type MultiPolygon,
  type Polygon,
  type Result,
  type RoofResult,
  type RoofShape,
} from "@opensun/data-model";
import { parseBuildingFootprint } from "./geometry.js";

export const PROVIDER = "overture";

export interface OvertureParseOptions {
  /** Metres per storey for `num_floors`. Default 3.0 (same constant as provider-osm's rule of thumb). */
  floorHeightMetres?: number;
}

export interface OvertureParseResult {
  candidates: BuildingCandidate[];
  /** One entry per rejected record. Never aborts the batch. */
  failures: Failure[];
}

const DEFAULT_FLOOR_HEIGHT_M = 3.0;

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);

const str = (v: unknown): string | undefined => {
  if (typeof v !== "string") return undefined;
  const t = v.trim();
  return t.length > 0 ? t : undefined;
};

const malformed = (detail: string, source: string): Failure => ({ kind: "malformed-input", detail, source });

// --- container normalization ------------------------------------------------

interface RawRecord {
  /** Index in the input, for failures with no usable id yet. */
  index: number;
  raw: unknown;
}

/**
 * Recognises the container shape only. Returns the list of per-record raw
 * values to try to parse; individual record validity is decided later.
 */
function extractRecords(input: unknown): { ok: true; value: RawRecord[] } | { ok: false; detail: string } {
  if (Array.isArray(input)) return { ok: true, value: input.map((raw, index) => ({ index, raw })) };
  if (isRecord(input) && input["type"] === "FeatureCollection" && Array.isArray(input["features"]))
    return { ok: true, value: input["features"].map((raw, index) => ({ index, raw })) };
  return {
    ok: false,
    detail: "input is neither an array of Overture building rows nor a GeoJSON FeatureCollection",
  };
}

interface NormalizedRecord {
  id: string | undefined;
  geometry: unknown;
  attrs: Record<string, unknown>;
}

/** Merges a GeoJSON Feature or bare Overture row into one {id, geometry, attrs} shape. */
function normalizeRecord(raw: unknown): { ok: true; value: NormalizedRecord } | { ok: false; reason: string } {
  if (!isRecord(raw)) return { ok: false, reason: "record is not an object" };
  const nestedProps = isRecord(raw["properties"]) ? (raw["properties"] as Record<string, unknown>) : {};
  const { properties: _properties, geometry: _geometry, ...rest } = raw;
  // A GeoJSON Feature's own `type: "Feature"` is envelope metadata, not the
  // Overture building `type` attribute (that one lives under `properties`) -
  // drop it so it cannot clobber the real attribute below.
  const isFeature = raw["type"] === "Feature";
  const { type: _envelopeType, ...topLevel } = rest;
  // Top-level fields win over nested `properties` on conflict.
  const attrs: Record<string, unknown> = { ...nestedProps, ...(isFeature ? topLevel : rest) };
  const id = str(raw["id"]) ?? str(nestedProps["id"]);
  return { ok: true, value: { id, geometry: raw["geometry"], attrs } };
}

// --- source / crossRef -------------------------------------------------------

/** `w123456789` / `way/123456789` / `r123` / `n123` -> `way/123456789` style OSM id. */
function normaliseOsmRecordId(recordId: string): string | undefined {
  const m = /^(way|w|relation|rel|r|node|n)\/?(\d+)$/i.exec(recordId.trim());
  if (m === null) return undefined;
  const kindRaw = (m[1] as string).toLowerCase();
  const kind = kindRaw.startsWith("w") ? "way" : kindRaw.startsWith("r") ? "relation" : "node";
  return `${kind}/${m[2]}`;
}

function crossRefsFrom(attrs: Record<string, unknown>): CrossRef[] {
  const sources = attrs["sources"];
  if (!Array.isArray(sources)) return [];
  const out: CrossRef[] = [];
  for (const s of sources) {
    if (!isRecord(s)) continue;
    if (s["dataset"] !== "OpenStreetMap") continue;
    const recordId = str(s["record_id"]);
    if (recordId === undefined) continue;
    const osmId = normaliseOsmRecordId(recordId);
    if (osmId !== undefined) out.push({ provider: "osm", sourceId: osmId });
  }
  return out;
}

function dataSourceRef(id: string, attrs: Record<string, unknown>): DataSourceRef {
  const dataset = str(attrs["theme"]) ?? "buildings";
  const version = str(attrs["version"]) ?? (attrs["update_time"] !== undefined ? String(attrs["update_time"]) : undefined);
  return {
    provider: PROVIDER,
    sourceId: id,
    dataset,
    ...(version === undefined ? {} : { version }),
  };
}

// --- height -------------------------------------------------------------------

interface ResolvedHeight {
  value: number;
  method: HeightMethod;
  issues: DataQualityResult["issues"];
  assumptions: DataQualityResult["assumptions"];
}

function resolveHeight(
  attrs: Record<string, unknown>,
  floorHeightMetres: number,
): { ok: true; value: ResolvedHeight | undefined } | { ok: false; reason: string } {
  const height = num(attrs["height"]);
  if (height !== undefined) return { ok: true, value: { value: height, method: "explicit-tag", issues: [], assumptions: [] } };

  const numFloors = num(attrs["num_floors"]);
  if (numFloors !== undefined) {
    const value = numFloors * floorHeightMetres;
    return {
      ok: true,
      value: {
        value,
        method: "levels",
        issues: ["inferred-height"],
        assumptions: [`${floorHeightMetres} m per storey (num_floors=${numFloors})`],
      },
    };
  }

  return { ok: true, value: undefined };
}

// --- roof -----------------------------------------------------------------

function mapRoofShape(raw: string): RoofShape {
  return isRoofShape(raw) ? raw : "other";
}

/**
 * `roof_height` is read as an ABSOLUTE ridge elevation and recorded only when it
 * reaches at least the building's own height. Overture's schema does not state
 * the tag's reference level, so a value below the stated height is discarded
 * rather than turned into a number; when one IS recorded, the interpretation
 * travels with it in `assumptions`.
 */
function resolveRoof(attrs: Record<string, unknown>, height: number | undefined, source: DataSourceRef): RoofResult | undefined {
  const rawShape = str(attrs["roof_shape"]);
  const roofHeight = num(attrs["roof_height"]);
  const ridgeHeight = roofHeight !== undefined && height !== undefined && roofHeight >= height ? roofHeight : undefined;

  if (rawShape === undefined && roofHeight === undefined) return undefined;

  const shape: RoofShape = rawShape !== undefined ? mapRoofShape(rawShape) : "unknown";
  const issues: DataQualityResult["issues"] = rawShape === undefined ? ["unknown-roof"] : [];
  const assumptions =
    ridgeHeight === undefined
      ? []
      : ["roof_height read as an absolute ridge elevation; the schema does not state its reference level"];

  return {
    shape,
    ...(ridgeHeight === undefined ? {} : { ridgeHeight }),
    quality: { level: rawShape !== undefined ? "explicit" : "unknown", issues, sources: [source], assumptions },
  };
}

// --- record -> candidate -----------------------------------------------------

function parseRecord(
  record: RawRecord,
  options: OvertureParseOptions,
): { ok: true; value: BuildingCandidate } | { ok: false; failure: Failure } {
  const at = `records[${record.index}]`;
  const normalized = normalizeRecord(record.raw);
  if (!normalized.ok) return { ok: false, failure: malformed(normalized.reason, at) };
  const { id, geometry, attrs } = normalized.value;

  if (id === undefined) return { ok: false, failure: malformed("id: missing or blank", at) };

  const theme = attrs["theme"];
  const type = attrs["type"];
  if (theme !== undefined && theme !== "buildings")
    return { ok: false, failure: malformed(`theme "${String(theme)}" is not the buildings theme`, id) };
  if (type !== undefined && type !== "building")
    return { ok: false, failure: malformed(`type "${String(type)}" is not a building`, id) };

  const footprint = parseBuildingFootprint(geometry, `${id}.geometry`);
  if (!footprint.ok) return { ok: false, failure: malformed(footprint.reason, id) };

  const minHeight = num(attrs["min_height"]);
  const baseHeight = minHeight ?? 0;

  const floorHeightMetres = options.floorHeightMetres ?? DEFAULT_FLOOR_HEIGHT_M;
  const resolved = resolveHeight(attrs, floorHeightMetres);
  if (!resolved.ok) return { ok: false, failure: malformed(resolved.reason, id) };

  if (resolved.value !== undefined && resolved.value.value <= baseHeight)
    return {
      ok: false,
      failure: malformed(`height ${resolved.value.value} m is not above min_height ${baseHeight} m`, id),
    };

  const source = dataSourceRef(id, attrs);

  const height: HeightResult | undefined =
    resolved.value === undefined
      ? undefined
      : {
          value: resolved.value.value,
          method: resolved.value.method,
          quality: {
            level: HEIGHT_METHOD_LEVEL[resolved.value.method],
            issues: resolved.value.issues,
            sources: [source],
            assumptions: resolved.value.assumptions,
          },
        };

  const roof = resolveRoof(attrs, height?.value, source);
  const crossRefs = crossRefsFrom(attrs);

  const candidate: BuildingCandidate = {
    candidateId: `overture:${id}`,
    footprint: footprint.value as Polygon | MultiPolygon,
    footprintQuality: { level: "explicit", issues: [], sources: [source], assumptions: [] },
    baseHeight,
    source,
    ...(height === undefined ? {} : { height }),
    ...(roof === undefined ? {} : { roof }),
    ...(crossRefs.length === 0 ? {} : { crossRefs }),
  };
  return { ok: true, value: candidate };
}

// --- entry point ---------------------------------------------------------

export function parseOvertureBuildings(input: unknown, options: OvertureParseOptions = {}): Result<OvertureParseResult> {
  const records = extractRecords(input);
  if (!records.ok) return err({ kind: "malformed-input", detail: records.detail });

  const out: OvertureParseResult = { candidates: [], failures: [] };
  for (const record of records.value) {
    const parsed = parseRecord(record, options);
    if (parsed.ok) out.candidates.push(parsed.value);
    else out.failures.push(parsed.failure);
  }
  return ok(out);
}
