/**
 * Scene -> MapLibre GeoJSON. Pure data shaping only: no science, no geometry math
 * beyond calling `@opensun/geometry`'s `enuToLonLat` (a display-edge coordinate
 * conversion, not an analysis step). The world model (`Scene`, `PrismShadow`) is
 * the source of truth; this module never invents geometry.
 */
import { enuToLonLat, type PolygonWithHoles, type Vec2 } from "@opensun/geometry";
import type { BuildingObstacle, HeightQuality, Scene } from "@opensun/data-model";
import type { SceneShadows } from "@opensun/shadow-cpu";

export type BuildingProperties = {
  id: string;
  heightQuality: HeightQuality;
  baseHeight: number;
  roofHeight: number;
};

/** Buildings from the world model, as fill-extrusion features. Never basemap tiles. */
export function buildingsToGeoJson(
  buildings: readonly BuildingObstacle[],
): GeoJSON.FeatureCollection<GeoJSON.Polygon | GeoJSON.MultiPolygon, BuildingProperties> {
  return {
    type: "FeatureCollection",
    features: buildings.map((b) => ({
      type: "Feature",
      properties: { id: b.id, heightQuality: b.heightQuality, baseHeight: b.baseHeight, roofHeight: b.roofHeight },
      geometry: b.footprint as unknown as GeoJSON.Polygon | GeoJSON.MultiPolygon,
    })),
  };
}

/**
 * The five quality-overlay classes named in the task, coarser than
 * `DataQualityLevel` itself: a conflict is shown regardless of the winning
 * level (it is information about the SELECTION, not the value), and
 * "missing" only fires when there is no quality signal at all.
 */
export type QualityClass = "authoritative" | "derived" | "inferred-default" | "conflict" | "missing";

/** Legacy `heightQuality` fallback for a building with no `quality` block yet (hand-built scenes). */
const LEGACY_TO_CLASS: Readonly<Record<HeightQuality, QualityClass>> = {
  surveyed: "authoritative",
  explicit: "authoritative",
  derived: "derived",
  levels: "derived",
  inferred: "inferred-default",
  default: "inferred-default",
};

/** Never an input to analysis — a rendering of `BuildingQuality`/`conflicts`, nothing more. */
function classifyBuildingQuality(b: BuildingObstacle): QualityClass {
  if ((b.conflicts?.length ?? 0) > 0) return "conflict";
  const level = b.quality?.height.level;
  if (level === undefined) return LEGACY_TO_CLASS[b.heightQuality];
  if (level === "authoritative" || level === "explicit") return "authoritative";
  if (level === "derived") return "derived";
  if (level === "inferred" || level === "default") return "inferred-default";
  return "missing"; // "unknown"
}

/** One-letter text label per class: the overlay's NON-COLOUR channel (also see app.tsx legend). */
export const QUALITY_CLASS_LABEL: Readonly<Record<QualityClass, string>> = {
  authoritative: "A",
  derived: "D",
  "inferred-default": "I",
  conflict: "C",
  missing: "M",
};

export type QualityProperties = {
  id: string;
  qualityClass: QualityClass;
  qualityLabel: string;
  /** So the overlay can be drawn as a thin cap ABOVE each building's own roof (app.tsx):
   * a flat `fill` layer at ground level renders BEHIND an opaque `fill-extrusion` roof
   * regardless of style layer order, so a ground-level overlay would be invisible. */
  roofHeight: number;
};

/**
 * Buildings classified for the quality overlay. A rendering of `quality`/`conflicts`
 * only — it never feeds back into `buildingsToGeoJson` or any analysis path.
 */
export function buildingsQualityToGeoJson(
  buildings: readonly BuildingObstacle[],
): GeoJSON.FeatureCollection<GeoJSON.Polygon | GeoJSON.MultiPolygon, QualityProperties> {
  return {
    type: "FeatureCollection",
    features: buildings.map((b) => {
      const qualityClass = classifyBuildingQuality(b);
      return {
        type: "Feature",
        properties: {
          id: b.id,
          qualityClass,
          qualityLabel: QUALITY_CLASS_LABEL[qualityClass],
          roofHeight: b.roofHeight,
        },
        geometry: b.footprint as unknown as GeoJSON.Polygon | GeoJSON.MultiPolygon,
      };
    }),
  };
}

function ringToLonLat(origin: Scene["origin"], ring: readonly Vec2[]): number[][] {
  const out = ring.map((v) => {
    const p = enuToLonLat(origin, v);
    return [p.lon, p.lat];
  });
  if (out.length > 0) out.push(out[0]!);
  return out;
}

function pieceToLonLat(origin: Scene["origin"], piece: PolygonWithHoles): number[][][] {
  return [ringToLonLat(origin, piece.outer), ...piece.holes.map((h) => ringToLonLat(origin, h))];
}

export type ShadowSkippedCount = { total: number; sunBelowMinAltitude: number; atOrBelowPlane: number };

/**
 * Every `kind: "shadow"` piece from `projectedShadows`, converted to lon/lat polygons.
 * `kind: "none"` pieces are skipped but counted, never silently dropped from the caller's
 * awareness (see `skipped` return).
 */
export function shadowsToGeoJson(
  origin: Scene["origin"],
  sceneShadows: SceneShadows,
): { geojson: GeoJSON.FeatureCollection<GeoJSON.Polygon>; skipped: ShadowSkippedCount } {
  const features: GeoJSON.Feature<GeoJSON.Polygon>[] = [];
  const skipped: ShadowSkippedCount = { total: 0, sunBelowMinAltitude: 0, atOrBelowPlane: 0 };
  for (const s of sceneShadows.shadows) {
    if (s.shadow.kind === "none") {
      skipped.total++;
      if (s.shadow.reason === "sun-at-or-below-min-altitude") skipped.sunBelowMinAltitude++;
      else skipped.atOrBelowPlane++;
      continue;
    }
    for (const piece of s.shadow.pieces) {
      features.push({
        type: "Feature",
        properties: { obstacleId: s.obstacleId, obstacleClass: s.obstacleClass },
        geometry: { type: "Polygon", coordinates: pieceToLonLat(origin, piece) },
      });
    }
  }
  return { geojson: { type: "FeatureCollection", features }, skipped };
}
