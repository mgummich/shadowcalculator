/**
 * Standard XYZ / "slippy map" Web Mercator tile maths (EPSG:3857, spherical).
 * Pure functions, degrees in/out because tile schemes are defined in degrees.
 */

/** Web Mercator is undefined at the poles; the scheme is cut at this latitude. */
export const MAX_MERCATOR_LAT_DEG = 85.0511287798066;

export type Tile = { readonly z: number; readonly x: number; readonly y: number };
/** Fractional tile coordinate: integer part = tile index, fraction = position inside it. */
export type TileFraction = { readonly z: number; readonly x: number; readonly y: number };

/** lon/lat (degrees) -> fractional tile coordinate at zoom `z`. Latitude is clamped. */
export function lonLatToTileFraction(lonDeg: number, latDeg: number, z: number): TileFraction {
  const n = 2 ** z;
  const lat = Math.min(MAX_MERCATOR_LAT_DEG, Math.max(-MAX_MERCATOR_LAT_DEG, latDeg));
  const latRad = (lat * Math.PI) / 180;
  return {
    z,
    x: ((lonDeg + 180) / 360) * n,
    y: ((1 - Math.log(Math.tan(latRad) + 1 / Math.cos(latRad)) / Math.PI) / 2) * n,
  };
}

/** lon/lat (degrees) -> containing tile at zoom `z`. */
export function lonLatToTile(lonDeg: number, latDeg: number, z: number): Tile {
  const f = lonLatToTileFraction(lonDeg, latDeg, z);
  return { z, x: Math.floor(f.x), y: Math.floor(f.y) };
}

/** Fractional tile coordinate -> lon/lat (degrees). Inverse of `lonLatToTileFraction`. */
export function tileFractionToLonLat(f: TileFraction): { lon: number; lat: number } {
  const n = 2 ** f.z;
  const latRad = Math.atan(Math.sinh(Math.PI * (1 - (2 * f.y) / n)));
  return { lon: (f.x / n) * 360 - 180, lat: (latRad * 180) / Math.PI };
}

/** North-west corner of a tile, lon/lat degrees. */
export function tileToLonLat(tile: Tile): { lon: number; lat: number } {
  return tileFractionToLonLat(tile);
}

/**
 * Pixel *centre* (px + 0.5, py + 0.5) inside a tile -> lon/lat degrees.
 * `px`/`py` are integer pixel indices, 0..tileSize-1, origin north-west.
 */
export function tilePixelToLonLat(
  tile: Tile,
  px: number,
  py: number,
  tileSize: number,
): { lon: number; lat: number } {
  return tileFractionToLonLat({
    z: tile.z,
    x: tile.x + (px + 0.5) / tileSize,
    y: tile.y + (py + 0.5) / tileSize,
  });
}

/** Ground resolution in metres per pixel at a latitude (spherical Mercator, R = 6378137). */
export function tileResolutionMetres(latDeg: number, z: number, tileSize: number): number {
  return (
    (2 * Math.PI * 6378137 * Math.cos((latDeg * Math.PI) / 180)) / (tileSize * 2 ** z)
  );
}
