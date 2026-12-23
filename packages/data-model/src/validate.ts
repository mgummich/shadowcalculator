// Trust boundary: raw external GeoJSON-ish input -> world model.
// Only external input passes through here. Normalised data is trusted.

import {
  err,
  ok,
  type BuildingObstacle,
  type Geometry,
  type HeightQuality,
  type LeafType,
  type MultiPolygon,
  type Point,
  type Polygon,
  type Position,
  type Result,
  type Source,
  type VegetationKind,
  type VegetationObstacle,
} from "./types.js";

const VEGETATION_KINDS: readonly VegetationKind[] = ["tree", "tree_row", "hedge", "wood"];
const LEAF_TYPES: readonly LeafType[] = ["broadleaved", "needleleaved", "mixed", "unknown"];

const bad = <T>(detail: string): Result<T> => err({ kind: "malformed-input", detail });

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);

/** Non-blank string, trimmed. */
const str = (v: unknown): string | undefined => {
  if (typeof v !== "string") return undefined;
  const t = v.trim();
  return t.length > 0 ? t : undefined;
};

const HEIGHT_QUALITIES: readonly string[] = ["surveyed", "explicit", "derived", "levels", "inferred", "default"];

function parsePosition(v: unknown, at: string): Result<Position> {
  if (!Array.isArray(v) || v.length < 2 || v.length > 3) return bad(`${at}: position must have 2 or 3 numbers`);
  const out: number[] = [];
  for (const c of v) {
    const n = num(c);
    if (n === undefined) return bad(`${at}: non-finite coordinate`);
    out.push(n);
  }
  const [lon, lat] = out as [number, number];
  if (lon < -180 || lon > 180) return bad(`${at}: longitude ${lon} out of range`);
  if (lat < -90 || lat > 90) return bad(`${at}: latitude ${lat} out of range`);
  return ok(out);
}

function parsePositions(v: unknown, at: string): Result<Position[]> {
  if (!Array.isArray(v)) return bad(`${at}: expected an array of positions`);
  const out: Position[] = [];
  for (let i = 0; i < v.length; i++) {
    const p = parsePosition(v[i], `${at}[${i}]`);
    if (!p.ok) return p;
    out.push(p.value);
  }
  return ok(out);
}

function parseRing(v: unknown, at: string): Result<Position[]> {
  const ps = parsePositions(v, at);
  if (!ps.ok) return ps;
  const ring = ps.value;
  if (ring.length < 4) return bad(`${at}: ring needs >= 4 positions, got ${ring.length}`);
  const first = ring[0] as Position;
  const last = ring[ring.length - 1] as Position;
  if (first.length !== last.length || first.some((c, i) => c !== last[i]))
    return bad(`${at}: ring is not closed`);
  // Fewer than 3 distinct positions cannot bound an area and yields zero-length edges
  // downstream. Collinear (still zero-area) rings pass here; see docs/DATA_MODEL.md.
  const distinct = new Set(ring.slice(0, -1).map((p) => `${p[0]},${p[1]}`));
  if (distinct.size < 3) return bad(`${at}: ring needs >= 3 distinct positions, got ${distinct.size}`);
  return ok(ring);
}

/**
 * Ring validation for a polygon's coordinate array: every position 2 or 3
 * finite numbers in range, every ring closed with >= 3 distinct positions.
 * Exported because a provider parsing a GeoJSON-shaped geometry (Overture)
 * must apply the SAME rules as this boundary rather than a second copy of them.
 */
export function parsePolygonRings(v: unknown, at: string): Result<Position[][]> {
  if (!Array.isArray(v) || v.length === 0) return bad(`${at}: polygon needs at least one ring`);
  const rings: Position[][] = [];
  for (let i = 0; i < v.length; i++) {
    const r = parseRing(v[i], `${at}[${i}]`);
    if (!r.ok) return r;
    rings.push(r.value);
  }
  return ok(rings);
}

/** Building footprint: Polygon or MultiPolygon only. */
function parseFootprint(input: unknown, at: string): Result<Polygon | MultiPolygon> {
  if (!isRecord(input)) return bad(`${at}: expected a GeoJSON geometry object`);
  if (input["type"] === "Polygon") {
    const rings = parsePolygonRings(input["coordinates"], `${at}.coordinates`);
    return rings.ok ? ok({ type: "Polygon", coordinates: rings.value }) : rings;
  }
  if (input["type"] === "MultiPolygon") {
    const coords = input["coordinates"];
    if (!Array.isArray(coords) || coords.length === 0)
      return bad(`${at}.coordinates: MultiPolygon needs at least one polygon`);
    const polys: Position[][][] = [];
    for (let i = 0; i < coords.length; i++) {
      const rings = parsePolygonRings(coords[i], `${at}.coordinates[${i}]`);
      if (!rings.ok) return rings;
      polys.push(rings.value);
    }
    return ok({ type: "MultiPolygon", coordinates: polys });
  }
  return bad(`${at}: unsupported geometry type ${JSON.stringify(input["type"])}`);
}

/** Point, LineString, Polygon or MultiPolygon. */
function parseGeometry(input: unknown, at: string): Result<Geometry> {
  if (!isRecord(input)) return bad(`${at}: expected a GeoJSON geometry object`);
  if (input["type"] === "Point") {
    const p = parsePosition(input["coordinates"], `${at}.coordinates`);
    return p.ok ? ok<Point>({ type: "Point", coordinates: p.value }) : p;
  }
  if (input["type"] === "LineString") {
    const ps = parsePositions(input["coordinates"], `${at}.coordinates`);
    if (!ps.ok) return ps;
    if (ps.value.length < 2) return bad(`${at}.coordinates: LineString needs >= 2 positions`);
    return ok({ type: "LineString", coordinates: ps.value });
  }
  return parseFootprint(input, at);
}

function parseSource(v: unknown, at: string): Result<Source> {
  if (!isRecord(v)) return bad(`${at}: missing provenance`);
  const provider = str(v["provider"]);
  const sourceId = str(v["sourceId"]);
  if (provider === undefined) return bad(`${at}.provider: missing`);
  if (sourceId === undefined) return bad(`${at}.sourceId: missing`);
  return ok({ provider, sourceId });
}

function parseDayOfYear(v: unknown, at: string): Result<number> {
  const n = num(v);
  if (n === undefined || !Number.isInteger(n)) return bad(`${at}: day-of-year must be an integer`);
  if (n < 1 || n > 366) return bad(`${at}: day-of-year ${n} out of range 1..366`);
  return ok(n);
}

/**
 * `heightQuality` is mandatory: the caller states how it knows the height.
 * No fallback is applied here — a provider that guesses must say "inferred"/"default".
 */
export function parseBuildingObstacle(input: unknown): Result<BuildingObstacle> {
  if (!isRecord(input)) return bad("building: expected an object");
  const id = str(input["id"]);
  if (id === undefined) return bad("building.id: missing or blank");

  const footprint = parseFootprint(input["footprint"], `building[${id}].footprint`);
  if (!footprint.ok) return footprint;

  const baseHeight = num(input["baseHeight"]);
  if (baseHeight === undefined) return bad(`building[${id}].baseHeight: missing or non-finite`);
  const roofHeight = num(input["roofHeight"]);
  if (roofHeight === undefined) return bad(`building[${id}].roofHeight: missing or non-finite`);
  if (roofHeight <= baseHeight)
    return bad(`building[${id}].roofHeight: ${roofHeight} must exceed baseHeight ${baseHeight}`);

  const heightQuality = input["heightQuality"];
  if (typeof heightQuality !== "string" || !HEIGHT_QUALITIES.includes(heightQuality))
    return bad(`building[${id}].heightQuality: missing or unknown (${HEIGHT_QUALITIES.join("|")})`);

  const source = parseSource(input["source"], `building[${id}].source`);
  if (!source.ok) return source;

  return ok({
    id,
    footprint: footprint.value,
    baseHeight,
    roofHeight,
    heightQuality: heightQuality as HeightQuality,
    source: source.value,
  });
}

export function parseVegetationObstacle(input: unknown): Result<VegetationObstacle> {
  if (!isRecord(input)) return bad("vegetation: expected an object");
  const id = str(input["id"]);
  if (id === undefined) return bad("vegetation.id: missing or blank");

  const geometry = parseGeometry(input["geometry"], `vegetation[${id}].geometry`);
  if (!geometry.ok) return geometry;

  const baseHeight = num(input["baseHeight"]);
  if (baseHeight === undefined) return bad(`vegetation[${id}].baseHeight: missing or non-finite`);
  const topHeight = num(input["topHeight"]);
  if (topHeight === undefined) return bad(`vegetation[${id}].topHeight: missing or non-finite`);
  if (topHeight <= baseHeight)
    return bad(`vegetation[${id}].topHeight: ${topHeight} must exceed baseHeight ${baseHeight}`);

  const transmission = input["transmission"];
  if (!isRecord(transmission)) return bad(`vegetation[${id}].transmission: missing`);
  const direct = num(transmission["direct"]);
  if (direct === undefined) return bad(`vegetation[${id}].transmission.direct: missing or non-finite`);
  if (direct < 0 || direct > 1)
    return bad(`vegetation[${id}].transmission.direct: ${direct} out of range 0..1`);

  const source = parseSource(input["source"], `vegetation[${id}].source`);
  if (!source.ok) return source;

  // Phase 2 descriptive fields. `kind` and `leafType` are closed enums and
  // `crownDiameterMetres` comes straight off an OSM tag, so all three are
  // checked here rather than merged onto the trusted result afterwards — the
  // boundary validator is the only place provider data is checked (AGENTS.md).
  const rawKind = input["kind"];
  if (rawKind !== undefined && !VEGETATION_KINDS.includes(rawKind as VegetationKind))
    return bad(`vegetation[${id}].kind: unknown value ${JSON.stringify(rawKind)}`);
  const rawLeafType = input["leafType"];
  if (rawLeafType !== undefined && !LEAF_TYPES.includes(rawLeafType as LeafType))
    return bad(`vegetation[${id}].leafType: unknown value ${JSON.stringify(rawLeafType)}`);
  const rawCrown = input["crownDiameterMetres"];
  let crownDiameterMetres: number | undefined;
  if (rawCrown !== undefined) {
    const crown = num(rawCrown);
    if (crown === undefined || crown <= 0)
      return bad(`vegetation[${id}].crownDiameterMetres: must be a positive finite number`);
    crownDiameterMetres = crown;
  }
  // `quality` is assembled in typed provider code from values already checked
  // above, never parsed from external JSON, so it is passed through unchecked.
  const quality = input["quality"] as VegetationObstacle["quality"];

  const base = {
    id,
    geometry: geometry.value,
    baseHeight,
    topHeight,
    transmission: { direct },
    source: source.value,
    ...(rawKind === undefined ? {} : { kind: rawKind as VegetationKind }),
    ...(crownDiameterMetres === undefined ? {} : { crownDiameterMetres }),
    ...(rawLeafType === undefined ? {} : { leafType: rawLeafType as LeafType }),
    ...(quality === undefined ? {} : { quality }),
  };

  const rawPhenology = input["phenology"];
  if (rawPhenology === undefined || rawPhenology === null) return ok(base);
  if (!isRecord(rawPhenology)) return bad(`vegetation[${id}].phenology: expected an object`);
  const rawStart = rawPhenology["leafOnStart"];
  const rawEnd = rawPhenology["leafOnEnd"];
  // Absent on both sides: no phenology known, emit no key rather than an empty object.
  if (rawStart === undefined && rawEnd === undefined) return ok(base);
  // A half-specified leaf-on window has no defensible interpretation; reject it.
  // The window itself is half-open [start, end): equal bounds mean leaf-off all year.
  if (rawStart === undefined || rawEnd === undefined)
    return bad(`vegetation[${id}].phenology: leafOnStart and leafOnEnd must be given together`);
  const start = parseDayOfYear(rawStart, `vegetation[${id}].phenology.leafOnStart`);
  if (!start.ok) return start;
  const end = parseDayOfYear(rawEnd, `vegetation[${id}].phenology.leafOnEnd`);
  if (!end.ok) return end;
  return ok({ ...base, phenology: { leafOnStart: start.value, leafOnEnd: end.value } });
}
