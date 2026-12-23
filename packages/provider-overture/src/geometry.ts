// Footprint validation for raw Overture geometry objects.
//
// This provider is a trust boundary (AGENTS.md "Validation Ownership"): every
// number is checked finite, every ring closed, every position 2 or 3 finite
// numbers. Geometry is never repaired, only accepted or rejected. Overture
// buildings are Polygon/MultiPolygon only; anything else is an unsupported
// geometry, not a malformed one, so the failure names the type it saw.
//
// The ring rules themselves are NOT restated here: `parsePolygonRings` from
// @opensun/data-model is the single implementation of them, so an Overture
// ring and a world-model ring can never disagree about what a valid ring is.

import { parsePolygonRings, type MultiPolygon, type Polygon, type Position } from "@opensun/data-model";

export type GeometryCheck =
  | { ok: true; value: Polygon | MultiPolygon }
  | { ok: false; reason: string; unsupportedType?: string };

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

/** Polygon or MultiPolygon only. Point/LineString/GeometryCollection/other -> unsupportedType. */
export function parseBuildingFootprint(input: unknown, at = "geometry"): GeometryCheck {
  if (!isRecord(input)) return { ok: false, reason: `${at}: expected a GeoJSON geometry object` };
  const type = input["type"];
  if (type === "Polygon") {
    const rings = parsePolygonRings(input["coordinates"], `${at}.coordinates`);
    return rings.ok ? { ok: true, value: { type: "Polygon", coordinates: rings.value } } : { ok: false, reason: rings.failure.detail };
  }
  if (type === "MultiPolygon") {
    const coords = input["coordinates"];
    if (!Array.isArray(coords) || coords.length === 0)
      return { ok: false, reason: `${at}.coordinates: MultiPolygon needs at least one polygon` };
    const polys: Position[][][] = [];
    for (let i = 0; i < coords.length; i++) {
      const rings = parsePolygonRings(coords[i], `${at}.coordinates[${i}]`);
      if (!rings.ok) return { ok: false, reason: rings.failure.detail };
      polys.push(rings.value);
    }
    return { ok: true, value: { type: "MultiPolygon", coordinates: polys } };
  }
  const typeName = typeof type === "string" ? type : JSON.stringify(type);
  return { ok: false, reason: `${at}: unsupported geometry type ${typeName}`, unsupportedType: typeName };
}
