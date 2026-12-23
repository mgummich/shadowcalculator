// Overpass JSON -> world model. Pure: no network, no DOM, deterministic.
// Every feature is independent — one broken feature yields one Failure and the
// batch continues. Geometry is never invented to make a feature parse.

import {
  err,
  ok,
  parseBuildingObstacle,
  type BuildingCandidate,
  type BuildingObstacle,
  type Failure,
  type MultiPolygon,
  type Polygon,
  type Position,
  type Result,
  type VegetationObstacle,
} from "@opensun/data-model";
import {
  assemblePolygons,
  closeRing,
  indexElements,
  stitchRings,
  wayPositions,
  type OsmElement,
  type OsmIndex,
  type OsmRelation,
  type OsmWay,
} from "./geometry.js";
import {
  buildBuildingCandidate,
  fallbackTop,
  legacyHeightQuality,
  PROVIDER,
  resolveBuildingHeight,
  validateTop,
  type OsmParseOptions,
  type Tags,
} from "./height.js";
import { buildVegetation, crownRing, vegKind, type GeometryProvenance, type VegKind } from "./vegetation.js";
import { tagLength } from "./height.js";

export { PROVIDER } from "./height.js";
export type { OsmParseOptions } from "./height.js";

export interface OsmParseResult {
  buildings: BuildingObstacle[];
  vegetation: VegetationObstacle[];
  /** One entry per feature that could not be converted. Never aborts the batch. */
  failures: Failure[];
}

/**
 * Candidate-path result: `parseOverpassCandidates` is the Phase 2 entry point.
 * Buildings come back as `BuildingCandidate`s (height absent when OSM states
 * nothing); vegetation is unchanged, since there is no vegetation candidate
 * type in the data model yet — one provider, one obstacle, no dedup needed.
 */
export interface OsmCandidateResult {
  candidates: BuildingCandidate[];
  vegetation: VegetationObstacle[];
  failures: Failure[];
}

/** Assumption: a mid-size street tree crown radius, used when `diameter_crown` is absent. */
const DEFAULT_CROWN_RADIUS_M = 3.0;

const malformed = (detail: string, source: string): Failure => ({
  kind: "malformed-input",
  detail,
  source,
});

const osmId = (e: { type: string; id: number }): string => `${e.type}/${e.id}`;

const isBuilding = (tags: Tags): boolean =>
  (tags["building"] !== undefined && tags["building"] !== "no") ||
  (tags["building:part"] !== undefined && tags["building:part"] !== "no");

// --- output sink -------------------------------------------------------
// One traversal (parseNode/parseWay/parseRelation) feeds both entry points.
// `mode` decides only how a building is emitted; vegetation is identical
// either way.

type Mode = "obstacles" | "candidates";

interface Sink {
  mode: Mode;
  buildings: BuildingObstacle[];
  candidates: BuildingCandidate[];
  vegetation: VegetationObstacle[];
  failures: Failure[];
}

function pushParsed<T>(result: Result<T>, into: T[], failures: Failure[], source: string): void {
  if (result.ok) into.push(result.value);
  else
    failures.push(
      result.failure.kind === "malformed-input" ? { ...result.failure, source } : result.failure,
    );
}

// --- feature builders ------------------------------------------------------

function buildingFrom(
  id: string,
  tags: Tags,
  footprint: Polygon | MultiPolygon,
  options: OsmParseOptions,
  sink: Sink,
): void {
  const h = resolveBuildingHeight(tags, options);
  if (!h.ok) {
    sink.failures.push(malformed(h.reason, id));
    return;
  }

  if (sink.mode === "candidates") {
    sink.candidates.push(buildBuildingCandidate(id, tags, footprint, h.value));
    return;
  }

  // Legacy path: a provider must always state a height, so the fallback
  // constant is applied here, exactly once, on the same resolution result the
  // candidate path leaves absent.
  const top = h.value.top ?? fallbackTop(tags, options);
  const invalid = validateTop(top, h.value.baseHeight);
  if (invalid !== undefined) {
    sink.failures.push(malformed(invalid, id));
    return;
  }
  pushParsed(
    parseBuildingObstacle({
      id,
      footprint,
      baseHeight: h.value.baseHeight,
      roofHeight: top.metres,
      heightQuality: legacyHeightQuality(top.method),
      source: { provider: PROVIDER, sourceId: id },
    }),
    sink.buildings,
    sink.failures,
    id,
  );
}

function vegetationFrom(
  id: string,
  tags: Tags,
  kind: VegKind,
  geometry: unknown,
  lat: number,
  geometryProvenance: GeometryProvenance,
  sink: Sink,
): void {
  pushParsed(buildVegetation(id, tags, kind, geometry, lat, geometryProvenance), sink.vegetation, sink.failures, id);
}

// --- element dispatch ------------------------------------------------------

function parseNode(node: { id: number; lat: number; lon: number; tags?: Tags }, sink: Sink): void {
  const tags = node.tags ?? {};
  if (vegKind(tags) !== "tree") return;
  const id = `node/${node.id}`;
  const crown = tagLength(tags, "diameter_crown");
  if (crown.state === "bad") {
    sink.failures.push(malformed(`diameter_crown="${crown.raw}" is not a length`, id));
    return;
  }
  // Approximation: a mapped tree is a point. We give it a circular crown so it
  // casts a shadow at all — radius from diameter_crown/2 when tagged, otherwise
  // a 3 m assumption. The resulting polygon is not surveyed extent.
  const radius = crown.state === "ok" ? crown.metres / 2 : DEFAULT_CROWN_RADIUS_M;
  if (radius <= 0) {
    sink.failures.push(malformed(`diameter_crown="${tags["diameter_crown"]}" is not positive`, id));
    return;
  }
  vegetationFrom(
    id,
    tags,
    "tree",
    { type: "Polygon", coordinates: [crownRing(node.lon, node.lat, radius)] },
    node.lat,
    { level: "derived", radiusM: radius, fromTag: crown.state === "ok" },
    sink,
  );
}

function parseWay(way: OsmWay, index: OsmIndex, options: OsmParseOptions, sink: Sink): void {
  const tags = way.tags ?? {};
  const veg = vegKind(tags);
  if (!isBuilding(tags) && veg === undefined) return;
  const id = osmId(way);

  const positions = wayPositions(way, index);
  if (!positions.ok) {
    sink.failures.push(malformed(positions.reason, id));
    return;
  }
  const line = positions.value;
  const lat = (line[0] as Position)[1] ?? 0;

  if (isBuilding(tags)) {
    const ring = closeRing(line, id);
    if (!ring.ok) {
      sink.failures.push(malformed(ring.reason, id));
      return;
    }
    buildingFrom(id, tags, { type: "Polygon", coordinates: [ring.value] }, options, sink);
    return;
  }

  if (veg === "tree_row" || veg === "hedge") {
    // Approximation: a row/hedge is modelled as its centreline, i.e. a screen of
    // zero plan width. OSM rarely gives a width; an invented one would be worse.
    vegetationFrom(id, tags, veg, { type: "LineString", coordinates: line }, lat, { level: "explicit" }, sink);
    return;
  }

  const ring = closeRing(line, id);
  if (!ring.ok) {
    sink.failures.push(malformed(ring.reason, id));
    return;
  }
  vegetationFrom(
    id,
    tags,
    veg as VegKind,
    { type: "Polygon", coordinates: [ring.value] },
    lat,
    { level: "explicit" },
    sink,
  );
}

function parseRelation(relation: OsmRelation, index: OsmIndex, options: OsmParseOptions, sink: Sink): void {
  const tags = relation.tags ?? {};
  const veg = vegKind(tags);
  if (!isBuilding(tags) && veg === undefined) return;
  const id = osmId(relation);
  if (tags["type"] !== "multipolygon") {
    sink.failures.push(malformed(`relation type "${tags["type"] ?? "(none)"}" is not supported`, id));
    return;
  }

  const outerLines: Position[][] = [];
  const innerLines: Position[][] = [];
  // A way listed twice would produce two coincident rings, i.e. doubled geometry
  // for the shadow engine. Take each member once; the same way under two roles
  // is invalid OSM (an outer plus an identical hole = a silent zero-area
  // building), so it fails the feature instead of being deduped away.
  const seen = new Map<string, string>();
  for (const member of relation.members) {
    const key = `${member.type}/${member.ref}`;
    const role = member.role === "inner" ? "inner" : "outer";
    const previous = seen.get(key);
    if (previous !== undefined) {
      if (previous === role) continue;
      sink.failures.push(malformed(`member ${key} is listed as both outer and inner`, id));
      return;
    }
    seen.set(key, role);
    if (member.type !== "way") {
      sink.failures.push(
        malformed(`member ${member.type}/${member.ref} is not a way; nested relations unsupported`, id),
      );
      return;
    }
    const way = index.ways.get(member.ref);
    if (way === undefined) {
      sink.failures.push(malformed(`missing member way ${member.ref}`, id));
      return;
    }
    const positions = wayPositions(way, index);
    if (!positions.ok) {
      sink.failures.push(malformed(positions.reason, id));
      return;
    }
    (member.role === "inner" ? innerLines : outerLines).push(positions.value);
  }
  if (outerLines.length === 0) {
    sink.failures.push(malformed("multipolygon has no outer member", id));
    return;
  }

  const outers = stitchRings(outerLines, id);
  if (!outers.ok) {
    sink.failures.push(malformed(outers.reason, id));
    return;
  }
  const inners = innerLines.length === 0 ? { ok: true as const, value: [] } : stitchRings(innerLines, id);
  if (!inners.ok) {
    sink.failures.push(malformed(inners.reason, id));
    return;
  }

  const polygons = assemblePolygons(outers.value, inners.value);
  const geometry: Polygon | MultiPolygon =
    polygons.length === 1
      ? { type: "Polygon", coordinates: polygons[0] as Position[][] }
      : { type: "MultiPolygon", coordinates: polygons };
  const lat = ((outers.value[0] as Position[])[0] as Position)[1] ?? 0;

  if (isBuilding(tags)) buildingFrom(id, tags, geometry, options, sink);
  else if (veg === "wood") vegetationFrom(id, tags, "wood", geometry, lat, { level: "explicit" }, sink);
  else sink.failures.push(malformed(`vegetation "${veg}" is not an area feature`, id));
}

// --- entry point -----------------------------------------------------------

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

/** Shape check only; per-element validity is a per-feature failure, not a batch abort. */
function validElement(v: unknown): v is OsmElement {
  if (!isRecord(v) || typeof v["id"] !== "number") return false;
  if (v["type"] === "node") return typeof v["lat"] === "number" && typeof v["lon"] === "number";
  if (v["type"] === "way") return Array.isArray(v["nodes"]);
  if (v["type"] === "relation") return Array.isArray(v["members"]);
  return false;
}

/** Shared traversal for both entry points below. Fails as a whole only when the response is not an Overpass result at all. */
function parseElements(raw: unknown, options: OsmParseOptions, sink: Sink): Result<void> {
  if (!isRecord(raw) || !Array.isArray(raw["elements"]))
    return err({ kind: "malformed-input", detail: "Overpass response has no `elements` array" });

  const elements: OsmElement[] = [];
  for (const [i, e] of (raw["elements"] as unknown[]).entries()) {
    if (validElement(e)) elements.push(e);
    else sink.failures.push(malformed("element is not a usable node/way/relation", `elements[${i}]`));
  }

  const index = indexElements(elements);
  // Ways used as multipolygon members are rendered through their relation only,
  // otherwise the same wall is emitted twice.
  const consumed = new Set<number>();
  for (const r of index.relations.values())
    if (r.tags?.["type"] === "multipolygon") for (const m of r.members) if (m.type === "way") consumed.add(m.ref);

  for (const e of elements) {
    if (e.type === "node") parseNode(e, sink);
    else if (e.type === "way") {
      if (!consumed.has(e.id)) parseWay(e, index, options, sink);
    } else parseRelation(e, index, options, sink);
  }
  return ok(undefined);
}

/** Overpass JSON -> obstacles + per-feature failures. THIN WRAPPER over the candidate path: same height resolution, fallback applied here. */
export function parseOverpassJson(raw: unknown, options: OsmParseOptions = {}): Result<OsmParseResult> {
  const sink: Sink = { mode: "obstacles", buildings: [], candidates: [], vegetation: [], failures: [] };
  const r = parseElements(raw, options, sink);
  if (!r.ok) return r;
  return ok({ buildings: sink.buildings, vegetation: sink.vegetation, failures: sink.failures });
}

/** Overpass JSON -> Phase 2 candidates + per-feature failures. Height absent when OSM states nothing. */
export function parseOverpassCandidates(raw: unknown, options: OsmParseOptions = {}): Result<OsmCandidateResult> {
  const sink: Sink = { mode: "candidates", buildings: [], candidates: [], vegetation: [], failures: [] };
  const r = parseElements(raw, options, sink);
  if (!r.ok) return r;
  return ok({ candidates: sink.candidates, vegetation: sink.vegetation, failures: sink.failures });
}
