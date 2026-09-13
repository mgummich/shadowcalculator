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
