// Overpass JSON -> world model. Pure: no network, no DOM, deterministic.
// Every feature is independent — one broken feature yields one Failure and the
// batch continues. Geometry is never invented to make a feature parse.

import {
  err,
  ok,
  parseBuildingObstacle,
  parseVegetationObstacle,
  type BuildingObstacle,
  type Failure,
  type HeightQuality,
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
import { parseLengthMetres } from "./length.js";

export const PROVIDER = "osm";

export interface OsmParseOptions {
  /** Metres per storey for `building:levels`. Default 3.0 (OSM wiki's own rule of thumb). */
  floorHeightMetres?: number;
  /** Blanket fallback when a building says nothing about its height. Default 8 m. */
  defaultBuildingHeightMetres?: number;
}

export interface OsmParseResult {
  buildings: BuildingObstacle[];
  vegetation: VegetationObstacle[];
  /** One entry per feature that could not be converted. Never aborts the batch. */
  failures: Failure[];
}

// ---------------------------------------------------------------------------
// Assumed constants. All of these are assumptions, not measurements; they are
// only ever emitted with heightQuality "inferred" or "default".
// ---------------------------------------------------------------------------

const DEFAULT_FLOOR_HEIGHT_M = 3.0;
const DEFAULT_BUILDING_HEIGHT_M = 8.0;

/** Typical heights by building type. Assumption; emitted as "inferred". */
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

/**
 * Vegetation defaults. Heights are assumptions for mid-latitude urban greenery.
 *
 * Tree / tree_row / wood transmission.direct follows the urban-climate
 * convention of a near-opaque leaf-on tree canopy: Konarska et al. (2014)
 * measured 0.02-0.05 transmissivity for common urban species in summer, and
 * SOLWEIG uses ~0.03. That citation covers urban trees only.
 *
 * hedge transmission is an UNCITED assumption: a clipped hedge is denser than
 * a tree canopy but shallower in the beam direction, and no measurement is
 * cited for it. Treat 0.1 as a placeholder to be replaced by a real source.
 *
 * Nothing in OSM states canopy transmissivity, so every value here is an
 * assumption, not per-object data.
 */
const VEG_DEFAULTS = {
  tree: { height: 10, transmission: 0.05 },
  tree_row: { height: 10, transmission: 0.05 },
  hedge: { height: 1.5, transmission: 0.1 },
  wood: { height: 15, transmission: 0.05 },
} as const;

/** Needleleaved canopies are denser year-round; 0.03 is the SOLWEIG-range value. */
const NEEDLELEAVED_TRANSMISSION = 0.03;
/** Crown radius when `diameter_crown` is absent. Assumption: a mid-size street tree. */
const DEFAULT_CROWN_RADIUS_M = 3.0;
/** Vertices used to approximate a circular crown. */
const CROWN_SEGMENTS = 12;
/** Northern-hemisphere leaf-on window, day-of-year. Assumption, mirrored below the equator. */
const LEAF_ON_NH = { start: 121, end: 305 } as const;

const METRES_PER_DEGREE_LAT = 111_320;

// ---------------------------------------------------------------------------

const malformed = (detail: string, source: string): Failure => ({
  kind: "malformed-input",
  detail,
  source,
});

type Tags = Record<string, string>;

const osmId = (e: { type: string; id: number }): string => `${e.type}/${e.id}`;

/** Length tag lookup that distinguishes "absent" from "present but nonsense". */
type TagLength = { state: "absent" } | { state: "ok"; metres: number } | { state: "bad"; raw: string };

function tagLength(tags: Tags, key: string): TagLength {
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

interface ResolvedHeight {
  baseHeight: number;
  roofHeight: number;
  heightQuality: HeightQuality;
}

/**
 * Height resolution order, recorded in heightQuality:
 *   height            -> explicit
 *   building:height   -> explicit
 *   building:levels   -> levels
 *   building type     -> inferred
 *   fallback constant -> default
 * "surveyed" is never emitted: no OSM tag claims survey provenance for a height
 * (source=survey describes the mapper's visit, not a measured height), so
 * upgrading to it would present inferred data as surveyed.
 * A tag that is present but unparseable is an error, not a reason to fall through.
 */
function resolveBuildingHeight(
  tags: Tags,
  options: OsmParseOptions = {},
): { ok: true; value: ResolvedHeight } | { ok: false; reason: string } {
  const floor = options.floorHeightMetres ?? DEFAULT_FLOOR_HEIGHT_M;
  const bad = (reason: string) => ({ ok: false as const, reason });

  // Base height first: min_height, else building:min_level x floor height, else ground.
  let baseHeight = 0;
  const minHeight = tagLength(tags, "min_height");
  if (minHeight.state === "bad") return bad(`min_height="${minHeight.raw}" is not a length`);
  if (minHeight.state === "ok") baseHeight = minHeight.metres;
  else {
    const minLevel = tagLevels(tags, "building:min_level", true);
    if (minLevel.state === "bad") return bad(`building:min_level="${minLevel.raw}" is not a number`);
    if (minLevel.state === "ok") baseHeight = minLevel.metres * floor;
  }

  const top = ((): { metres: number; quality: HeightQuality } | { reason: string } => {
    for (const key of ["height", "building:height"] as const) {
      const t = tagLength(tags, key);
      if (t.state === "bad") return { reason: `${key}="${t.raw}" is not a length` };
      if (t.state === "ok") return { metres: t.metres, quality: "explicit" };
    }
    const levels = tagLevels(tags, "building:levels");
    if (levels.state === "bad") return { reason: `building:levels="${levels.raw}" is not a number` };
    if (levels.state === "ok") return { metres: levels.metres * floor, quality: "levels" };

    const type = tags["building"] ?? tags["building:part"];
    const inferred = type === undefined ? undefined : BUILDING_TYPE_HEIGHT_M[type];
    if (inferred !== undefined) return { metres: inferred, quality: "inferred" };

    return {
      metres: options.defaultBuildingHeightMetres ?? DEFAULT_BUILDING_HEIGHT_M,
      quality: "default",
    };
  })();

  if ("reason" in top) return bad(top.reason);
  if (top.metres <= baseHeight)
    return bad(`roof height ${top.metres} m is not above base height ${baseHeight} m`);
  return { ok: true, value: { baseHeight, roofHeight: top.metres, heightQuality: top.quality } };
}

const isBuilding = (tags: Tags): boolean =>
  (tags["building"] !== undefined && tags["building"] !== "no") ||
  (tags["building:part"] !== undefined && tags["building:part"] !== "no");

type VegKind = keyof typeof VEG_DEFAULTS;

function vegKind(tags: Tags): VegKind | undefined {
  if (tags["natural"] === "tree") return "tree";
  if (tags["natural"] === "tree_row") return "tree_row";
  if (tags["barrier"] === "hedge") return "hedge";
  if (tags["natural"] === "wood" || tags["landuse"] === "forest") return "wood";
  return undefined;
}

/** ponytail: circle approximated by a 12-gon; exact enough next to a 3 m radius assumption. */
function crownRing(lon: number, lat: number, radiusM: number): Position[] {
  const dLat = radiusM / METRES_PER_DEGREE_LAT;
  const dLon = dLat / Math.max(Math.cos((lat * Math.PI) / 180), 1e-6);
  const ring: Position[] = [];
  for (let i = 0; i < CROWN_SEGMENTS; i++) {
    const a = (2 * Math.PI * i) / CROWN_SEGMENTS;
    ring.push([lon + dLon * Math.cos(a), lat + dLat * Math.sin(a)]);
  }
  ring.push(ring[0] as Position);
  return ring;
}

function vegetationHeights(
  tags: Tags,
  kind: VegKind,
): { ok: true; base: number; top: number } | { ok: false; reason: string } {
  const h = tagLength(tags, "height");
  if (h.state === "bad") return { ok: false, reason: `height="${h.raw}" is not a length` };
  const top = h.state === "ok" ? h.metres : VEG_DEFAULTS[kind].height;

  const min = tagLength(tags, "min_height");
  if (min.state === "bad") return { ok: false, reason: `min_height="${min.raw}" is not a length` };
  const base = min.state === "ok" ? min.metres : 0;

  if (top <= base) return { ok: false, reason: `top height ${top} m is not above base ${base} m` };
  return { ok: true, base, top };
}

function vegetationTransmission(tags: Tags, kind: VegKind): number {
  if (tags["leaf_type"] === "needleleaved") return NEEDLELEAVED_TRANSMISSION;
  return VEG_DEFAULTS[kind].transmission;
}

function phenology(tags: Tags, lat: number): { leafOnStart: number; leafOnEnd: number } | undefined {
  if (tags["leaf_cycle"] !== "deciduous") return undefined;
  // Assumption: a fixed mid-latitude leaf-on window, mirrored in the southern
  // hemisphere. OSM states the cycle, never the dates.
  return lat >= 0
    ? { leafOnStart: LEAF_ON_NH.start, leafOnEnd: LEAF_ON_NH.end }
    : { leafOnStart: LEAF_ON_NH.end, leafOnEnd: LEAF_ON_NH.start };
}

// --- feature builders ------------------------------------------------------

function pushParsed<T>(
  result: Result<T>,
  into: T[],
  failures: Failure[],
  source: string,
): void {
  if (result.ok) into.push(result.value);
  else
    failures.push(
      result.failure.kind === "malformed-input"
        ? { ...result.failure, source }
        : result.failure,
    );
}

function buildingFrom(
  id: string,
  tags: Tags,
  footprint: { type: "Polygon" | "MultiPolygon"; coordinates: unknown },
  options: OsmParseOptions,
  out: OsmParseResult,
): void {
  const h = resolveBuildingHeight(tags, options);
  if (!h.ok) {
    out.failures.push(malformed(h.reason, id));
    return;
  }
  pushParsed(
    parseBuildingObstacle({
      id,
      footprint,
      ...h.value,
      source: { provider: PROVIDER, sourceId: id },
    }),
    out.buildings,
    out.failures,
    id,
  );
}

function vegetationFrom(
  id: string,
  tags: Tags,
  kind: VegKind,
  geometry: unknown,
  lat: number,
  out: OsmParseResult,
): void {
  const h = vegetationHeights(tags, kind);
  if (!h.ok) {
    out.failures.push(malformed(h.reason, id));
    return;
  }
  const pheno = phenology(tags, lat);
  pushParsed(
    parseVegetationObstacle({
      id,
      geometry,
      baseHeight: h.base,
      topHeight: h.top,
      transmission: { direct: vegetationTransmission(tags, kind) },
      ...(pheno === undefined ? {} : { phenology: pheno }),
      source: { provider: PROVIDER, sourceId: id },
    }),
    out.vegetation,
    out.failures,
    id,
  );
}

// --- element dispatch ------------------------------------------------------

function parseNode(node: { id: number; lat: number; lon: number; tags?: Tags }, out: OsmParseResult): void {
  const tags = node.tags ?? {};
  if (vegKind(tags) !== "tree") return;
  const id = `node/${node.id}`;
  const crown = tagLength(tags, "diameter_crown");
  if (crown.state === "bad") {
    out.failures.push(malformed(`diameter_crown="${crown.raw}" is not a length`, id));
    return;
  }
  // Approximation: a mapped tree is a point. We give it a circular crown so it
  // casts a shadow at all — radius from diameter_crown/2 when tagged, otherwise
  // a 3 m assumption. The resulting polygon is not surveyed extent.
  const radius = crown.state === "ok" ? crown.metres / 2 : DEFAULT_CROWN_RADIUS_M;
  if (radius <= 0) {
    out.failures.push(malformed(`diameter_crown="${tags["diameter_crown"]}" is not positive`, id));
    return;
  }
  vegetationFrom(
    id,
    tags,
    "tree",
    { type: "Polygon", coordinates: [crownRing(node.lon, node.lat, radius)] },
    node.lat,
    out,
  );
}

function parseWay(way: OsmWay, index: OsmIndex, options: OsmParseOptions, out: OsmParseResult): void {
  const tags = way.tags ?? {};
  const veg = vegKind(tags);
  if (!isBuilding(tags) && veg === undefined) return;
  const id = osmId(way);

  const positions = wayPositions(way, index);
  if (!positions.ok) {
    out.failures.push(malformed(positions.reason, id));
    return;
  }
  const line = positions.value;
  const lat = (line[0] as Position)[1] ?? 0;

  if (isBuilding(tags)) {
    const ring = closeRing(line, id);
    if (!ring.ok) {
      out.failures.push(malformed(ring.reason, id));
      return;
    }
    buildingFrom(id, tags, { type: "Polygon", coordinates: [ring.value] }, options, out);
    return;
  }

  if (veg === "tree_row" || veg === "hedge") {
    // Approximation: a row/hedge is modelled as its centreline, i.e. a screen of
    // zero plan width. OSM rarely gives a width; an invented one would be worse.
    vegetationFrom(id, tags, veg, { type: "LineString", coordinates: line }, lat, out);
    return;
  }

  const ring = closeRing(line, id);
  if (!ring.ok) {
    out.failures.push(malformed(ring.reason, id));
    return;
  }
  vegetationFrom(id, tags, veg as VegKind, { type: "Polygon", coordinates: [ring.value] }, lat, out);
}

function parseRelation(
  relation: OsmRelation,
  index: OsmIndex,
  options: OsmParseOptions,
  out: OsmParseResult,
): void {
  const tags = relation.tags ?? {};
  const veg = vegKind(tags);
  if (!isBuilding(tags) && veg === undefined) return;
  const id = osmId(relation);
  if (tags["type"] !== "multipolygon") {
    out.failures.push(malformed(`relation type "${tags["type"] ?? "(none)"}" is not supported`, id));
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
      out.failures.push(malformed(`member ${key} is listed as both outer and inner`, id));
      return;
    }
    seen.set(key, role);
    if (member.type !== "way") {
      out.failures.push(
        malformed(`member ${member.type}/${member.ref} is not a way; nested relations unsupported`, id),
      );
      return;
    }
    const way = index.ways.get(member.ref);
    if (way === undefined) {
      out.failures.push(malformed(`missing member way ${member.ref}`, id));
      return;
    }
    const positions = wayPositions(way, index);
    if (!positions.ok) {
      out.failures.push(malformed(positions.reason, id));
      return;
    }
    (member.role === "inner" ? innerLines : outerLines).push(positions.value);
  }
  if (outerLines.length === 0) {
    out.failures.push(malformed("multipolygon has no outer member", id));
    return;
  }

  const outers = stitchRings(outerLines, id);
  if (!outers.ok) {
    out.failures.push(malformed(outers.reason, id));
    return;
  }
  const inners = innerLines.length === 0 ? { ok: true as const, value: [] } : stitchRings(innerLines, id);
  if (!inners.ok) {
    out.failures.push(malformed(inners.reason, id));
    return;
  }

  const polygons = assemblePolygons(outers.value, inners.value);
  const geometry =
    polygons.length === 1
      ? { type: "Polygon" as const, coordinates: polygons[0] as Position[][] }
      : { type: "MultiPolygon" as const, coordinates: polygons };
  const lat = ((outers.value[0] as Position[])[0] as Position)[1] ?? 0;

  if (isBuilding(tags)) buildingFrom(id, tags, geometry, options, out);
  else if (veg === "wood") vegetationFrom(id, tags, "wood", geometry, lat, out);
  else out.failures.push(malformed(`vegetation "${veg}" is not an area feature`, id));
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

/**
 * Overpass JSON -> obstacles + per-feature failures.
 * Fails as a whole only when the response is not an Overpass result at all.
 */
export function parseOverpassJson(raw: unknown, options: OsmParseOptions = {}): Result<OsmParseResult> {
  if (!isRecord(raw) || !Array.isArray(raw["elements"]))
    return err({ kind: "malformed-input", detail: "Overpass response has no `elements` array" });

  const out: OsmParseResult = { buildings: [], vegetation: [], failures: [] };
  const elements: OsmElement[] = [];
  for (const [i, e] of (raw["elements"] as unknown[]).entries()) {
    if (validElement(e)) elements.push(e);
    else out.failures.push(malformed("element is not a usable node/way/relation", `elements[${i}]`));
  }

  const index = indexElements(elements);
  // Ways used as multipolygon members are rendered through their relation only,
  // otherwise the same wall is emitted twice.
  const consumed = new Set<number>();
  for (const r of index.relations.values())
    if (r.tags?.["type"] === "multipolygon")
      for (const m of r.members) if (m.type === "way") consumed.add(m.ref);

  for (const e of elements) {
    if (e.type === "node") parseNode(e, out);
    else if (e.type === "way") {
      if (!consumed.has(e.id)) parseWay(e, index, options, out);
    } else parseRelation(e, index, options, out);
  }
  return ok(out);
}
