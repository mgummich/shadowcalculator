import { describe, expect, it } from "vitest";
import type { DemTile } from "./dem.js";
import { type ElevationGrid, sampleElevation, tileKey } from "./grid.js";
import { lonLatToTile, tilePixelToLonLat, tileToLonLat } from "./tile.js";

const Z = 14;
const SIZE = 8;

/** Synthetic grid over the given tile range; height comes from the pixel indices. */
function makeGrid(
  x0: number,
  x1: number,
  y0: number,
  y1: number,
  heightAt: (globalPx: number, globalPy: number) => number,
): ElevationGrid {
  const tiles = new Map<string, DemTile>();
  for (let tx = x0; tx <= x1; tx++) {
    for (let ty = y0; ty <= y1; ty++) {
      const heights = new Float32Array(SIZE * SIZE);
      for (let py = 0; py < SIZE; py++) {
        for (let px = 0; px < SIZE; px++) {
          heights[py * SIZE + px] = heightAt(tx * SIZE + px, ty * SIZE + py);
        }
      }
      tiles.set(tileKey(tx, ty), { width: SIZE, height: SIZE, heights });
    }
  }
  return { zoom: Z, tileSize: SIZE, tiles };
}

const home = lonLatToTile(13.377704, 52.516275, Z);
/** lon/lat of a pixel centre given in global pixel coordinates. */
function atPixel(gx: number, gy: number): { lon: number; lat: number } {
  return tilePixelToLonLat({ z: Z, x: Math.floor(gx / SIZE), y: Math.floor(gy / SIZE) }, gx % SIZE, gy % SIZE, SIZE);
}
/** lon/lat of an arbitrary (possibly fractional) global pixel centre coordinate. */
function atFraction(gx: number, gy: number): { lon: number; lat: number } {
  return tileToLonLat({ z: Z, x: (gx + 0.5) / SIZE, y: (gy + 0.5) / SIZE });
}

describe("elevation grid", () => {
  const ramp = makeGrid(home.x - 1, home.x + 1, home.y - 1, home.y + 1, (gx) => gx * 10);

  it("returns the exact node value at a pixel centre", () => {
    for (const [dx, dy] of [[0, 0], [3, 5], [7, 7]] as const) {
      const gx = home.x * SIZE + dx;
      const gy = home.y * SIZE + dy;
      const p = atPixel(gx, gy);
      const s = sampleElevation(ramp, p.lon, p.lat);
      expect(s.ok).toBe(true);
      if (!s.ok) return;
      expect(s.value).toBeCloseTo(gx * 10, 6);
    }
  });

  it("returns the midpoint value halfway along a linear ramp", () => {
    const gx = home.x * SIZE + 2;
    const gy = home.y * SIZE + 2;
    const p = atFraction(gx + 0.5, gy);
    const s = sampleElevation(ramp, p.lon, p.lat);
    expect(s.ok).toBe(true);
    if (!s.ok) return;
    expect(s.value).toBeCloseTo((gx + 0.5) * 10, 4);
  });

  it("interpolates across a tile edge with no seam", () => {
    // Last pixel of one tile and first pixel of the next, halfway between.
    const gx = (home.x + 1) * SIZE - 1;
    const gy = home.y * SIZE + 4;
    const p = atFraction(gx + 0.5, gy);
    const s = sampleElevation(ramp, p.lon, p.lat);
    expect(s.ok).toBe(true);
    if (!s.ok) return;
    expect(s.value).toBeCloseTo((gx + 0.5) * 10, 4);
  });

  it("reports a hole instead of interpolating over a missing tile", () => {
    const holed: ElevationGrid = {
      ...ramp,
      tiles: new Map([...ramp.tiles].filter(([k]) => k !== tileKey(home.x + 1, home.y))),
    };
    const p = atPixel((home.x + 1) * SIZE + 2, home.y * SIZE + 2);
    const s = sampleElevation(holed, p.lon, p.lat);
    expect(s.ok).toBe(false);
    if (s.ok) return;
    expect(s.failure.kind).toBe("data-limitation");
    expect(s.failure.detail).toContain("missing");
  });

  it("reports a hole when only a bilinear neighbour is missing", () => {
    const holed: ElevationGrid = {
      ...ramp,
      tiles: new Map([...ramp.tiles].filter(([k]) => k !== tileKey(home.x + 1, home.y))),
    };
    // Last pixel of the present tile: its eastern neighbour is in the missing tile.
    const p = atFraction((home.x + 1) * SIZE - 0.5, home.y * SIZE + 2);
    expect(sampleElevation(holed, p.lon, p.lat).ok).toBe(false);
  });

  it("rejects a tile whose size disagrees with the grid", () => {
    const bad: ElevationGrid = {
      ...ramp,
      tiles: new Map([...ramp.tiles, [tileKey(home.x, home.y), { width: 4, height: 4, heights: new Float32Array(16) }]]),
    };
    const p = atPixel(home.x * SIZE + 2, home.y * SIZE + 2);
    const s = sampleElevation(bad, p.lon, p.lat);
    expect(s.ok).toBe(false);
    if (s.ok) return;
    expect(s.failure.kind).toBe("malformed-input");
  });
});
