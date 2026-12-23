/**
 * @opensun/terrain — DEM tiles, elevation sampling and terrain horizon.
 *
 * No DOM, no canvas, no fetch: raw DEM bytes are an input. Fetching and PNG
 * decoding belong to a provider/transport layer. Everything here is usable in
 * pure analysis with nothing rendered.
 */
export type { Tile } from "./tile.js";
export { lonLatToTile, lonLatToTileFraction, tilePixelToLonLat } from "./tile.js";
export type { DemEncoding, DemTile } from "./dem.js";
export { decodeDemPixel } from "./dem.js";
export type { ElevationGrid } from "./grid.js";
export { sampleElevation, tileKey } from "./grid.js";
export type { HorizonMarchOptions, TerrainHorizon } from "./horizon.js";
export { EARTH_RADIUS_M, isSunBlockedByTerrain, marchTerrainHorizon } from "./horizon.js";
export type { DemSource, ElevationGridLoad, LoadElevationGridRequest } from "./source.js";
export {
  TERRARIUM_SOURCE,
  MAPBOX_TERRAIN_RGB_SOURCE,
  demResolutionMetres,
  loadElevationGrid,
  loadElevationGridWithFallback,
} from "./source.js";
