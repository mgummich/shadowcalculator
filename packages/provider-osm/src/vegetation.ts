// Vegetation classification, geometry, and Phase-2 quality/provenance.
// Geometry, height and transmission are three independent DataQualityResults:
// OSM states some of them explicitly and never states canopy transmissivity
// at all, so collapsing them into one score would hide that difference.

import {
  err,
  ok,
  parseVegetationObstacle,
  type DataQualityIssue,
  type DataQualityResult,
  type LeafType,
  type Position,
  type Result,
  type VegetationKind,
  type VegetationObstacle,
  type VegetationQuality,
} from "@opensun/data-model";
import { PROVIDER, tagLength, type Tags } from "./height.js";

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
 * assumption, not per-object data; `quality.transmission` reflects that with
 * level "inferred" and issue "approximate-transmission" on every vegetation
 * obstacle, regardless of kind.
 */
const VEG_DEFAULTS = {
  tree: { height: 10, transmission: 0.05 },
  tree_row: { height: 10, transmission: 0.05 },
  hedge: { height: 1.5, transmission: 0.1 },
  wood: { height: 15, transmission: 0.05 },
} as const;

/** Needleleaved canopies are denser year-round; 0.03 is the SOLWEIG-range value. */
const NEEDLELEAVED_TRANSMISSION = 0.03;
/** Vertices used to approximate a circular crown. */
const CROWN_SEGMENTS = 12;
/** Northern-hemisphere leaf-on window, day-of-year. Assumption, mirrored below the equator. */
const LEAF_ON_NH = { start: 121, end: 305 } as const;

const METRES_PER_DEGREE_LAT = 111_320;

export type VegKind = VegetationKind;

export function vegKind(tags: Tags): VegKind | undefined {
  if (tags["natural"] === "tree") return "tree";
  if (tags["natural"] === "tree_row") return "tree_row";
  if (tags["barrier"] === "hedge") return "hedge";
  if (tags["natural"] === "wood" || tags["landuse"] === "forest") return "wood";
  return undefined;
}

/** ponytail: circle approximated by a 12-gon; exact enough next to a 3 m radius assumption. */
export function crownRing(lon: number, lat: number, radiusM: number): Position[] {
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

type TopSource = "height" | "est_height" | "default";

/**
 * Top height: `height`, else `est_height` (an estimate, but the only other
 * per-object statement OSM offers), else the kind's default. `min_height`
 * sets the base, same as for buildings.
 */
function vegetationHeights(
  tags: Tags,
  kind: VegKind,
): { ok: true; base: number; top: number; topSource: TopSource } | { ok: false; reason: string } {
  const h = tagLength(tags, "height");
  if (h.state === "bad") return { ok: false, reason: `height="${h.raw}" is not a length` };
  const est = h.state === "absent" ? tagLength(tags, "est_height") : { state: "absent" as const };
  if (est.state === "bad") return { ok: false, reason: `est_height="${est.raw}" is not a length` };

  const [top, topSource]: [number, TopSource] =
    h.state === "ok"
      ? [h.metres, "height"]
      : est.state === "ok"
        ? [est.metres, "est_height"]
        : [VEG_DEFAULTS[kind].height, "default"];

  const min = tagLength(tags, "min_height");
  if (min.state === "bad") return { ok: false, reason: `min_height="${min.raw}" is not a length` };
  const base = min.state === "ok" ? min.metres : 0;

  if (top <= base) return { ok: false, reason: `top height ${top} m is not above base ${base} m` };
  return { ok: true, base, top, topSource };
}

function vegetationTransmission(tags: Tags, kind: VegKind): number {
  if (tags["leaf_type"] === "needleleaved") return NEEDLELEAVED_TRANSMISSION;
  return VEG_DEFAULTS[kind].transmission;
}

export function phenology(tags: Tags, lat: number): { leafOnStart: number; leafOnEnd: number } | undefined {
  if (tags["leaf_cycle"] !== "deciduous") return undefined;
  // Assumption: a fixed mid-latitude leaf-on window, mirrored in the southern
  // hemisphere. OSM states the cycle, never the dates.
  return lat >= 0
    ? { leafOnStart: LEAF_ON_NH.start, leafOnEnd: LEAF_ON_NH.end }
    : { leafOnStart: LEAF_ON_NH.end, leafOnEnd: LEAF_ON_NH.start };
}

function leafType(tags: Tags): LeafType {
  const v = tags["leaf_type"];
  return v === "broadleaved" || v === "needleleaved" || v === "mixed" ? v : "unknown";
}

/** How the geometry was obtained: OSM's own line/ring, or a crown circle synthesised from a point. */
export type GeometryProvenance =
  | { level: "explicit" }
  | { level: "derived"; radiusM: number; fromTag: boolean };

function buildVegetationQuality(
  sourceId: string,
  kind: VegKind,
  topSource: TopSource,
  geometry: GeometryProvenance,
  transmissionValue: number,
): VegetationQuality {
  const source = { provider: PROVIDER, sourceId };

  const geometryQuality: DataQualityResult =
    geometry.level === "explicit"
      ? { level: "explicit", issues: [], sources: [source], assumptions: [] }
      : {
          level: "derived",
          issues: [],
          sources: [source],
          assumptions: [
            geometry.fromTag
              ? `circular crown of radius ${geometry.radiusM} m from diameter_crown`
              : `circular crown of radius ${geometry.radiusM} m (default; no diameter_crown tag)`,
          ],
        };

  const heightIssues: DataQualityIssue[] = topSource === "default" ? ["incomplete-vegetation"] : [];
  const heightQuality: DataQualityResult =
    topSource === "default"
      ? {
          level: "default",
          issues: heightIssues,
          sources: [source],
          assumptions: [`${VEG_DEFAULTS[kind].height} m default height for ${kind}`],
        }
      : { level: "explicit", issues: [], sources: [source], assumptions: [] };

  // Nothing in OSM states canopy transmissivity, so this is never better than
  // "inferred" and always carries "approximate-transmission".
  const transmissionAssumption =
    kind === "hedge"
      ? `${transmissionValue} canopy transmission for hedge — UNCITED placeholder, no measurement source`
      : `${transmissionValue} canopy transmission for leaf-on ${kind} canopy (Konarska et al. 2014; SOLWEIG ~0.03)`;
  const transmissionQuality: DataQualityResult = {
    level: "inferred",
    issues: ["approximate-transmission"],
    sources: [source],
    assumptions: [transmissionAssumption],
  };

  return { geometry: geometryQuality, height: heightQuality, transmission: transmissionQuality };
}

/**
 * Builds a full `VegetationObstacle`. Every field — including the Phase 2
 * `kind`, `crownDiameterMetres`, `leafType` and `quality` — goes through
 * `parseVegetationObstacle`, so the boundary validator remains the only place
 * OSM data is checked and nothing is merged onto a trusted result afterwards.
 */
export function buildVegetation(
  id: string,
  tags: Tags,
  kind: VegKind,
  geometry: unknown,
  lat: number,
  geometryProvenance: GeometryProvenance,
): Result<VegetationObstacle> {
  const h = vegetationHeights(tags, kind);
  if (!h.ok) return err({ kind: "malformed-input", detail: h.reason });

  const transmissionValue = vegetationTransmission(tags, kind);
  const pheno = phenology(tags, lat);
  const crown = tagLength(tags, "diameter_crown");

  return parseVegetationObstacle({
    id,
    geometry,
    baseHeight: h.base,
    topHeight: h.top,
    transmission: { direct: transmissionValue },
    ...(pheno === undefined ? {} : { phenology: pheno }),
    source: { provider: PROVIDER, sourceId: id },
    kind,
    ...(crown.state === "ok" ? { crownDiameterMetres: crown.metres } : {}),
    leafType: leafType(tags),
    quality: buildVegetationQuality(id, kind, h.topSource, geometryProvenance, transmissionValue),
  });
}
