/**
 * @opensun/terrain — DEM tiles, elevation sampling and terrain horizon.
 *
 * No DOM, no canvas, no fetch: raw DEM bytes are an input. Fetching and PNG
 * decoding belong to a provider/transport layer. Everything here is usable in
 * pure analysis with nothing rendered.
 */
export type { Tile, TileFraction } from "./tile.js";
export {
  MAX_MERCATOR_LAT_DEG,
  lonLatToTile,
  lonLatToTileFraction,
  tileFractionToLonLat,
  tilePixelToLonLat,
  tileResolutionMetres,
  tileToLonLat,
} from "./tile.js";
export type { DemEncoding, DemTile } from "./dem.js";
export { decodeDemPixel, decodeDemTile } from "./dem.js";
export type { ElevationGrid } from "./grid.js";
export { observerGroundElevation, sampleElevation, tileKey } from "./grid.js";
export type { HorizonMarchOptions, TerrainHorizon } from "./horizon.js";
export {
  DEFAULT_REFRACTION_COEFFICIENT,
  EARTH_RADIUS_M,
  curvatureDrop,
  isSunBlockedByTerrain,
  marchTerrainHorizon,
} from "./horizon.js";
