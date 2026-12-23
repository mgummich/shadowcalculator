// CityJSON 1.1 -> `BuildingCandidate[]`. Pure: no network, no filesystem.
//
// SCOPE (deliberately small — see AGENTS.md "smallest useful change"):
//   - CityObject types: `Building`, `BuildingPart` only. Everything else
//     (Road, TINRelief, SolitaryVegetationObject, ...) is skipped SILENTLY —
//     a city model legitimately contains them, that is not an error.
//   - Geometry types: `Solid`, `MultiSurface`. `CompositeSolid`/`MultiSolid`/
//     `GeometryInstance` are named in a failure entry and the object is
//     skipped; supporting them needs boolean-solid handling this pass does
//     not attempt.
//   - CRS: OpenSun's world model is WGS84 lon/lat degrees. This module NEVER
//     reprojects. `metadata.referenceSystem` must name EPSG:4326 or
//     EPSG:4979, or be absent (vertices then assumed already WGS84 degrees,
//     checked by the per-vertex range validation below). Any other CRS is
//     REJECTED for the whole document with `unsupported-capability` — never
//     silently placed in the wrong spot. A projected-CRS path needs a real
//     reprojection library and is out of scope here.
//   - Roof geometry: the CPU engine extrudes flat prisms (see
//     `RoofResult` in `@opensun/data-model`), so an LoD2+ pitched/hipped roof
//     surface is recorded as metadata (shape, ridge height) but its 3D shape
//     is not rendered. This is a known, reported limitation, not a bug here.
//   - A `Building` that carries BOTH children and its own geometry yields a
//     candidate of its own alongside each child's: in CityGML that is the
//     normal "LoD1 envelope plus LoD2 parts" structure, and the two are
//     deliberately never merged (see conflate's part-vs-whole rule), so the
//     envelope and its parts both become obstacles. Known, not hidden.

import {
  dataQuality,
  err,
  ok,
  HEIGHT_METHOD_LEVEL,
  isRoofShape,
  type BuildingCandidate,
  type DataQualityResult,
  type DataSourceRef,
  type Failure,
  type HeightMethod,
  type HeightResult,
  type Polygon,
  type Position,
  type Result,
  type RoofResult,
  type RoofShape,
} from "@opensun/data-model";
import { extractSurfaces, readTransform, resolveVertices, ringArea, ringPositions, type RawSurface, type RealVertex } from "./geometry.js";

export const PROVIDER = "cityjson";

export interface CityJsonParseOptions {
  /** Metres per storey for `attributes.storeysAboveGround`. Default 3.0. */
  floorHeightMetres?: number;
}

export interface CityJsonParseResult {
  candidates: BuildingCandidate[];
  failures: Failure[];
}

const DEFAULT_FLOOR_HEIGHT_M = 3.0;
/** Two ring/roof z-values within this many metres are treated as "the same height". */
const Z_TOLERANCE_M = 0.05;

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

const malformed = (detail: string): Failure => ({ kind: "malformed-input", detail });

/**
 * "Leading number" of an LoD, as required to pick the highest LoD
 * deterministically: "2.2" and "2" are both level 2; "1.3" is level 1.
 * Non-numeric/absent LoD sorts lowest so it never wins over a real one.
 */
function lodLevel(lod: unknown): number {
  const text = typeof lod === "number" ? String(lod) : typeof lod === "string" ? lod : undefined;
  if (text === undefined) return -Infinity;
  const leading = text.split(".")[0] as string;
  const n = Number.parseInt(leading, 10);
  return Number.isFinite(n) ? n : -Infinity;
}

interface CityObjectRaw {
  type: string;
  geometry?: unknown;
  attributes?: unknown;
  children?: unknown;
  parents?: unknown;
}

function readCityObject(v: unknown): CityObjectRaw | undefined {
  if (!isRecord(v) || typeof v["type"] !== "string") return undefined;
  return v as unknown as CityObjectRaw;
}

/** EPSG code from a `metadata.referenceSystem` URI like `.../EPSG/0/7415`. */
function crsCode(referenceSystem: unknown): string | undefined {
  if (typeof referenceSystem !== "string") return undefined;
  const parts = referenceSystem.split("/");
  return parts[parts.length - 1];
}

const SUPPORTED_CRS_CODES = new Set(["4326", "4979"]);

interface SelectedGeometry {
  type: "Solid" | "MultiSurface";
  lod: unknown;
  surfaces: RawSurface[];
}

/** Picks the highest-LoD geometry entry; reports an unsupported type/shape as a Failure. */
function selectGeometry(geometryList: unknown, objId: string): { ok: true; value: SelectedGeometry | undefined } | { ok: false; failure: Failure } {
  if (!Array.isArray(geometryList) || geometryList.length === 0) return { ok: true, value: undefined };
  const indexed = geometryList.map((g, i) => ({ g, i }));
  // Stable sort: ties keep original array order, i.e. "first wins".
  indexed.sort((a, b) => lodLevel(isRecord(b.g) ? b.g["lod"] : undefined) - lodLevel(isRecord(a.g) ? a.g["lod"] : undefined));
  const chosen = indexed[0] as { g: unknown; i: number };
  const g = chosen.g;
  if (!isRecord(g)) return { ok: false, failure: malformed(`${objId}: geometry[${chosen.i}] is not an object`) };
  const type = g["type"];
  if (type !== "Solid" && type !== "MultiSurface") {
    return {
      ok: false,
      failure: { kind: "unsupported-capability", detail: `${objId}: geometry type "${String(type)}" (lod ${JSON.stringify(g["lod"])}) is not supported; only Solid and MultiSurface are` },
    };
  }
  const surfaces = extractSurfaces(type, g["boundaries"], g["semantics"]);
  if (!surfaces.ok) return { ok: false, failure: surfaces.failure };
  return { ok: true, value: { type, lod: g["lod"], surfaces: surfaces.value } };
}

/** min/max z (absolute elevation) over every vertex index referenced by a set of surfaces. */
function zRange(surfaces: readonly RawSurface[], vertices: readonly RealVertex[]): { min: number; max: number } | undefined {
  let min = Infinity;
  let max = -Infinity;
  let any = false;
  for (const s of surfaces) {
    for (const ring of s.rings) {
      for (const idx of ring) {
        const v = vertices[idx];
        if (v === undefined) continue; // reported separately when the ring is turned into positions
        any = true;
        const z = v[2];
        if (z < min) min = z;
        if (z > max) max = z;
      }
    }
  }
  return any ? { min, max } : undefined;
}

function surfaceToPolygonRings(surface: RawSurface, vertices: readonly RealVertex[], at: string): Result<Position[][]> {
  const rings: Position[][] = [];
  for (let i = 0; i < surface.rings.length; i++) {
    const r = ringPositions(surface.rings[i] as readonly number[], vertices, `${at}.ring[${i}]`);
    if (!r.ok) return r;
    rings.push(r.value);
  }
  return ok(rings);
}

/**
 * Ground footprint: prefer a semantically-tagged `GroundSurface` (authoritative);
 * otherwise fall back to the largest-area surface whose vertices all sit
 * within `Z_TOLERANCE_M` of the geometry's minimum z (derived). Never invents
 * a ring — an object with no candidate surface is rejected.
 */
function deriveFootprint(
  surfaces: readonly RawSurface[],
  vertices: readonly RealVertex[],
  minZ: number,
  objId: string,
): { ok: true; value: { rings: Position[][]; authoritative: boolean } } | { ok: false; failure: Failure } {
  const tagged = surfaces.filter((s) => s.semanticType === "GroundSurface");
  const pickLargest = (candidates: readonly RawSurface[]): { ok: true; value: Position[][] } | { ok: false; failure: Failure } => {
    let best: Position[][] | undefined;
    let bestArea = -1;
    for (let i = 0; i < candidates.length; i++) {
      const surface = candidates[i] as RawSurface;
      const rings = surfaceToPolygonRings(surface, vertices, `${objId}.groundCandidate[${i}]`);
      if (!rings.ok) return rings;
      const area = ringArea(rings.value[0] as Position[]);
      if (area > bestArea) {
        bestArea = area;
        best = rings.value;
      }
    }
    return best === undefined ? { ok: false, failure: malformed(`${objId}: no ground ring could be derived`) } : { ok: true, value: best };
  };

  if (tagged.length > 0) {
    const picked = pickLargest(tagged);
    return picked.ok ? { ok: true, value: { rings: picked.value, authoritative: true } } : picked;
  }

  const nearGround = surfaces.filter((s) =>
    s.rings.every((ring) =>
      ring.every((idx) => {
        const v = vertices[idx];
        return v !== undefined && Math.abs(v[2] - minZ) <= Z_TOLERANCE_M;
      }),
    ),
  );
  if (nearGround.length === 0) return { ok: false, failure: malformed(`${objId}: no ground surface could be derived (no GroundSurface semantics and nothing at the minimum z)`) };
  const picked = pickLargest(nearGround);
  return picked.ok ? { ok: true, value: { rings: picked.value, authoritative: false } } : picked;
}

/**
 * `topZ` is the max z of the WALL/ground surfaces (semantics-excluding
 * RoofSurface) when semantics distinguish them, else the max z of the whole
 * geometry. This is deliberate: the CPU engine extrudes a flat prism up to
 * `height`, so `height` must represent the eaves (top of walls), not the
 * ridge apex — the ridge is recorded separately in `RoofResult.ridgeHeight`.
 * Folding the apex into `height` would make `ridgeHeight` always equal to it
 * and never usable to say "ridge is higher than the flat-prism top".
 */
function deriveHeight(
  attributes: Record<string, unknown>,
  minZ: number,
  topZ: number,
  lod: number,
  source: DataSourceRef,
  lodAssumption: string,
  options: CityJsonParseOptions,
): HeightResult | undefined {
  const measured = attributes["measuredHeight"];
  if (typeof measured === "number" && Number.isFinite(measured) && measured > 0) {
    return {
      value: measured,
      method: "explicit-tag",
      quality: dataQuality(HEIGHT_METHOD_LEVEL["explicit-tag"], source, [], [lodAssumption]),
    };
  }

  const extent = topZ - minZ;
  if (extent > 0) {
    const method: HeightMethod = lod >= 2 ? "authoritative-lod" : "geometry-derived";
    return {
      value: extent,
      method,
      quality: dataQuality(HEIGHT_METHOD_LEVEL[method], source, [], [
        lodAssumption,
        `absolute elevation observed: minZ=${minZ.toFixed(2)} m (baseHeight recorded as 0, ground-relative)`,
        // The level is decided by the LoD number alone. A CityJSON document carries no
        // statement of how its geometry was obtained, so the survey claim is an
        // assumption and has to travel with the value (AGENTS.md: never present
        // inferred geometry as surveyed, keep provenance visible).
        ...(method === "authoritative-lod"
          ? ["LoD >= 2 treated as a surveyed/cadastral 3D model: the document does not state how its geometry was obtained"]
          : []),
      ]),
    };
  }

  const storeys = attributes["storeysAboveGround"];
  if (typeof storeys === "number" && Number.isFinite(storeys) && storeys > 0) {
    const floor = options.floorHeightMetres ?? DEFAULT_FLOOR_HEIGHT_M;
    return {
      value: storeys * floor,
      method: "levels",
      quality: dataQuality(HEIGHT_METHOD_LEVEL["levels"], source, [], [`${floor} m assumed per storey`]),
    };
  }

  return undefined;
}

function deriveRoof(surfaces: readonly RawSurface[], vertices: readonly RealVertex[], minZ: number, lod: number, source: DataSourceRef, height: HeightResult | undefined, attributes: Record<string, unknown>): RoofResult | undefined {
  const roofSurfaces = surfaces.filter((s) => s.semanticType === "RoofSurface");
  if (roofSurfaces.length === 0) return undefined;
  const range = zRange(roofSurfaces, vertices);
  if (range === undefined) return undefined;

  const flat = range.max - range.min <= Z_TOLERANCE_M;
  let shape: RoofShape;
  if (flat) shape = "flat";
  else {
    const tag = typeof attributes["roofType"] === "string" ? attributes["roofType"].toLowerCase() : undefined;
    shape = tag !== undefined && isRoofShape(tag) ? tag : "other";
  }

  const ridgeAboveGround = range.max - minZ;
  const ridgeHeight = height !== undefined && ridgeAboveGround > height.value ? ridgeAboveGround : undefined;

  const level = lod >= 2 ? "authoritative" : "derived";
  const issues = shape === "other" || shape === "unknown" ? (["unknown-roof"] as const) : ([] as const);
  const quality: DataQualityResult = dataQuality(level, source, issues, []);
  return ridgeHeight === undefined ? { shape, quality } : { shape, ridgeHeight, quality };
}

/**
 * The parent Building this CityObject belongs to, when the document actually
 * contains it. A BuildingPart that names no resolvable parent is rejected rather
 * than left floating; a resolvable one is kept as its own obstacle (a stepped
 * building must keep its real silhouette), so the id is used to SAY so, not to
 * merge anything.
 */
function resolveParentId(id: string, obj: CityObjectRaw, all: ReadonlyMap<string, CityObjectRaw>): string | undefined {
  if (Array.isArray(obj.parents) && typeof obj.parents[0] === "string") {
    const parentId = obj.parents[0];
    if (all.has(parentId)) return parentId;
  }
  for (const [candidateId, candidate] of all) {
    if (candidate.type === "Building" && Array.isArray(candidate.children) && candidate.children.includes(id)) return candidateId;
  }
  return undefined;
}

function processObject(
  id: string,
  obj: CityObjectRaw,
  all: ReadonlyMap<string, CityObjectRaw>,
  vertices: readonly RealVertex[],
  dataset: string | undefined,
  docVersion: string | undefined,
  options: CityJsonParseOptions,
  out: CityJsonParseResult,
): void {
  const selected = selectGeometry(obj.geometry, id);
  if (!selected.ok) {
    out.failures.push(selected.failure);
    return;
  }
  if (selected.value === undefined) {
    // A Building with children and no geometry of its own contributes no
    // candidate; that is normal CityJSON structure, not a failure.
    const hasChildren = Array.isArray(obj.children) && obj.children.length > 0;
    if (!hasChildren) out.failures.push(malformed(`${id}: no supported geometry`));
    return;
  }

  const { type, lod, surfaces } = selected.value;
  const lodStr = JSON.stringify(lod);
  const lodNum = lodLevel(lod);
  const lodAssumption = `selected LoD ${lodStr} ${type} geometry (highest of ${Array.isArray(obj.geometry) ? obj.geometry.length : 0} available)`;

  // Validate every vertex index up front, independent of which surface later
  // ends up as the footprint/roof: an out-of-range index anywhere in the
  // object's geometry is a malformed record, not something to silently drop.
  for (const surface of surfaces) {
    for (const ring of surface.rings) {
      for (const idx of ring) {
        if (!Number.isInteger(idx) || idx < 0 || idx >= vertices.length) {
          out.failures.push(malformed(`${id}: vertex index ${idx} out of range (0..${vertices.length - 1})`));
          return;
        }
      }
    }
  }

  const range = zRange(surfaces, vertices);
  if (range === undefined) {
    out.failures.push(malformed(`${id}: geometry has no vertices`));
    return;
  }

  const footprint = deriveFootprint(surfaces, vertices, range.min, id);
  if (!footprint.ok) {
    out.failures.push(footprint.failure);
    return;
  }

  let isPart = false;
  let parentId: string | undefined;
  if (obj.type === "BuildingPart") {
    parentId = resolveParentId(id, obj, all);
    if (parentId === undefined) {
      out.failures.push(malformed(`${id}: BuildingPart has no resolvable parent Building`));
      return;
    }
    isPart = true;
  }

  const source: DataSourceRef = {
    provider: PROVIDER,
    sourceId: id,
    ...(dataset === undefined ? {} : { dataset }),
    ...(docVersion === undefined ? {} : { version: docVersion }),
  };

  const attributes = isRecord(obj.attributes) ? obj.attributes : {};
  const nonRoofSurfaces = surfaces.filter((s) => s.semanticType !== "RoofSurface");
  const nonRoofRange = zRange(nonRoofSurfaces, vertices) ?? range;
  const height = deriveHeight(attributes, range.min, nonRoofRange.max, lodNum, source, lodAssumption, options);
  const roof = deriveRoof(surfaces, vertices, range.min, lodNum, source, height, attributes);
  /** Child BuildingParts present in this document; they become separate obstacles. */
  const partChildren = (Array.isArray(obj.children) ? obj.children : []).filter(
    (childId): childId is string => typeof childId === "string" && all.get(childId)?.type === "BuildingPart",
  );

  const footprintQuality = dataQuality(
    footprint.value.authoritative ? "authoritative" : "derived",
    source,
    [],
    [
      lodAssumption,
      // The level already says "derived"; this says WHICH guess was made, so a split-level
      // base that the lowest-z / largest-area rule mis-picks cannot look surveyed.
      ...(footprint.value.authoritative
        ? []
        : [
            `ground surface chosen by the lowest-z / largest-area rule: the document states no GroundSurface semantics for ${id}, so a split-level base may be mis-picked`,
          ]),
      // Envelope and parts are never merged (a part-vs-whole merge would erase a stepped
      // building's real silhouette), so this relationship is SAID rather than acted on:
      // without it, two overlapping obstacles would appear for one building with no
      // explanation anywhere in the world model.
      ...(parentId === undefined
        ? []
        : [`BuildingPart of ${parentId}: kept as its own obstacle, never merged with the parent`]),
      ...(partChildren.length === 0
        ? []
        : [
            `has BuildingPart children (${partChildren.join(", ")}) modelled as separate obstacles: this envelope and its parts are both in the world model`,
          ]),
    ],
  );

  const candidate: BuildingCandidate = {
    candidateId: `cityjson:${id}`,
    footprint: { type: "Polygon", coordinates: footprint.value.rings } as Polygon,
    footprintQuality,
    baseHeight: 0,
    source,
    ...(height === undefined ? {} : { height }),
    ...(roof === undefined ? {} : { roof }),
    ...(isPart ? { isPart } : {}),
  };
  out.candidates.push(candidate);
}

/**
 * CityJSON 1.1 document -> `BuildingCandidate[]`. `err(malformed-input)` only
 * when the document is not CityJSON at all. `err(unsupported-capability)`
 * when the whole document's CRS cannot be trusted as WGS84 (see module
 * header). Otherwise one bad CityObject yields one `failures` entry and the
 * batch continues.
 */
export function parseCityJson(input: unknown, options: CityJsonParseOptions = {}): Result<CityJsonParseResult> {
  if (!isRecord(input)) return err({ kind: "malformed-input", detail: "input is not an object" });
  if (input["type"] !== "CityJSON") return err({ kind: "malformed-input", detail: `document type is "${String(input["type"])}", expected "CityJSON"` });
  if (typeof input["version"] !== "string") return err({ kind: "malformed-input", detail: "document has no `version`" });
  if (!Array.isArray(input["vertices"])) return err({ kind: "malformed-input", detail: "document has no `vertices` array" });
  if (!isRecord(input["CityObjects"])) return err({ kind: "malformed-input", detail: "document has no `CityObjects` object" });

  const metadata = isRecord(input["metadata"]) ? input["metadata"] : undefined;
  const code = crsCode(metadata?.["referenceSystem"]);
  if (code !== undefined && !SUPPORTED_CRS_CODES.has(code)) {
    return err({
      kind: "unsupported-capability",
      detail: `CityJSON referenceSystem EPSG:${code} is not supported; only geographic WGS84 (EPSG:4326/4979) is. Reprojection is out of scope for provider-cityjson.`,
    });
  }

  const transform = readTransform(input["transform"]);
  const vertices = resolveVertices(input["vertices"], transform);
  if (!vertices.ok) return vertices;

  const dataset = (() => {
    const v = metadata?.["datasetTitle"] ?? metadata?.["identifier"];
    return typeof v === "string" ? v : undefined;
  })();
  const docVersion = input["version"];

  const rawObjects = input["CityObjects"] as Record<string, unknown>;
  const all = new Map<string, CityObjectRaw>();
  for (const [id, v] of Object.entries(rawObjects)) {
    const obj = readCityObject(v);
    if (obj !== undefined) all.set(id, obj);
  }

  const out: CityJsonParseResult = { candidates: [], failures: [] };
  for (const [id, obj] of all) {
    if (obj.type !== "Building" && obj.type !== "BuildingPart") continue; // silently skipped, not a failure
    processObject(id, obj, all, vertices.value, dataset, docVersion, options, out);
  }
  return ok(out);
}
