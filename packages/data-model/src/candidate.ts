// Provider candidates: the intermediate stage between a provider's own schema
// and the final world model.
//
//   raw provider data -> validate -> normalized candidate -> identity/dedup
//   -> field-level selection -> final OpenSun feature
//
// A candidate is already normalized (metres, WGS84 degrees, validated
// geometry), but it is NOT yet a world-model obstacle: it may lack a height
// entirely, and several candidates may describe the same real building. No
// provider-specific type survives past this point.

import type { DataQualityResult, HeightResult, RoofResult } from "./quality.js";
import type { MultiPolygon, Polygon } from "./types.js";
import type { DataSourceRef } from "./quality.js";

/** An identifier this record claims for the same real-world feature elsewhere. */
export interface CrossRef {
  provider: string;
  sourceId: string;
}

/**
 * One provider's account of one building.
 *
 * `height` is OPTIONAL and is left absent when the provider knows nothing: the
 * fallback constant is applied once, during selection, so a provider never
 * competes with its own guess against another provider's measurement.
 */
export interface BuildingCandidate {
  /** Unique within a load: `${provider}:${sourceId}`. */
  candidateId: string;
  footprint: Polygon | MultiPolygon;
  footprintQuality: DataQualityResult;
  /** Metres above ground at the footprint; bottom of the extruded prism. */
  baseHeight: number;
  height?: HeightResult;
  roof?: RoofResult;
  source: DataSourceRef;
  crossRefs?: readonly CrossRef[];
  /** True when the record describes a part of a larger building (OSM building:part, CityJSON BuildingPart). */
  isPart?: boolean;
}
