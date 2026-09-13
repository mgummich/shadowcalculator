import { err, ok, type Result } from "@opensun/data-model";
import type { DemTile } from "./dem.js";
import { lonLatToTileFraction } from "./tile.js";

/**
 * A set of decoded DEM tiles at one zoom, sampled bilinearly.
 *
 * Coverage is explicit: a sample whose 2x2 neighbourhood touches a tile that is
 * not in the map is a hole and returns a Failure. Holes are never filled by
 * extrapolation or by interpolating across the gap — a fabricated elevation is
 * worse than a reported one.
 */
export type ElevationGrid = {
  readonly zoom: number;
  /** Pixels per tile edge; every tile in `tiles` must match. */
  readonly tileSize: number;
  /** Key is `tileKey(x, y)`. */
  readonly tiles: ReadonlyMap<string, DemTile>;
};

/** Map key for a tile within one grid (the zoom is fixed by the grid). */
export function tileKey(x: number, y: number): string {
  return `${x}/${y}`;
}

/** Bilinear elevation in metres at a WGS84 lon/lat (degrees). */
export function sampleElevation(
  grid: ElevationGrid,
  lonDeg: number,
  latDeg: number,
): Result<number> {
  const n = 2 ** grid.zoom;
  const f = lonLatToTileFraction(lonDeg, latDeg, grid.zoom);
  // Global pixel coordinates, then shift by half a pixel: sample values live at
  // pixel centres, so pixel i covers centre coordinate i.
  const gx = f.x * grid.tileSize - 0.5;
  const gy = f.y * grid.tileSize - 0.5;
  const x0 = Math.floor(gx);
  const y0 = Math.floor(gy);
  const tx = gx - x0;
  const ty = gy - y0;

  let acc = 0;
  for (let dy = 0; dy <= 1; dy++) {
    for (let dx = 0; dx <= 1; dx++) {
      const w = (dx === 0 ? 1 - tx : tx) * (dy === 0 ? 1 - ty : ty);
      if (w === 0) continue;
      const h = pixelAt(grid, x0 + dx, y0 + dy, n);
      if (!h.ok) return h;
      acc += w * h.value;
    }
  }
  return ok(acc);
}

/** Elevation at one global pixel. x wraps around the world; y outside the map is a hole. */
function pixelAt(grid: ElevationGrid, gx: number, gy: number, n: number): Result<number> {
  const size = grid.tileSize;
  const worldPixels = n * size;
  const wx = ((gx % worldPixels) + worldPixels) % worldPixels;
  if (gy < 0 || gy >= worldPixels) {
    return err({
      kind: "data-limitation",
      detail: `latitude outside the Web Mercator map at zoom ${grid.zoom}`,
    });
  }
  const tileX = Math.floor(wx / size);
  const tileY = Math.floor(gy / size);
  const tile = grid.tiles.get(tileKey(tileX, tileY));
  if (tile === undefined) {
    return err({
      kind: "data-limitation",
      detail: `DEM hole: tile ${grid.zoom}/${tileX}/${tileY} is missing`,
    });
  }
  if (tile.width !== size || tile.height !== size) {
    return err({
      kind: "malformed-input",
      detail: `tile ${grid.zoom}/${tileX}/${tileY} is ${tile.width}x${tile.height}, grid tileSize is ${size}`,
    });
  }
  const px = wx - tileX * size;
  const py = gy - tileY * size;
  return ok(tile.heights[py * size + px] as number);
}

/**
 * Ground elevation under an observer, metres. Same sampling as `sampleElevation`
 * — named separately because "the observer stands on a hole" is a distinct thing
 * for a caller to report.
 */
export function observerGroundElevation(
  grid: ElevationGrid,
  lonDeg: number,
  latDeg: number,
): Result<number> {
  return sampleElevation(grid, lonDeg, latDeg);
}
