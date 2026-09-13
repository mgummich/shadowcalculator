import { describe, expect, it } from "vitest";
import {
  lonLatToTile,
  lonLatToTileFraction,
  tileFractionToLonLat,
  tilePixelToLonLat,
  tileResolutionMetres,
} from "./tile.js";

/** Independent transcription of the standard slippy-map formula (OSM wiki). */
function referenceTile(lon: number, lat: number, z: number): { x: number; y: number } {
  const n = 2 ** z;
  const latRad = (lat * Math.PI) / 180;
  return {
    x: Math.floor(((lon + 180) / 360) * n),
    y: Math.floor(
      ((1 - Math.asinh(Math.tan(latRad)) / Math.PI) / 2) * n,
    ),
  };
}

describe("tile maths", () => {
  it("z=0 is one tile for the whole world", () => {
    for (const [lon, lat] of [
      [0, 0],
      [-179.9, 84],
      [179.9, -84],
      [13.4, 52.5],
    ] as const) {
      expect(lonLatToTile(lon, lat, 0)).toEqual({ z: 0, x: 0, y: 0 });
    }
  });

  it("z=1 splits into the four expected quadrants", () => {
    expect(lonLatToTile(-90, 45, 1)).toEqual({ z: 1, x: 0, y: 0 });
    expect(lonLatToTile(90, 45, 1)).toEqual({ z: 1, x: 1, y: 0 });
    expect(lonLatToTile(-90, -45, 1)).toEqual({ z: 1, x: 0, y: 1 });
    expect(lonLatToTile(90, -45, 1)).toEqual({ z: 1, x: 1, y: 1 });
  });

  it("matches the known z=14 tile for the Brandenburg Gate", () => {
    // 13.377704 E, 52.516275 N -> 14/8800/5373
    expect(lonLatToTile(13.377704, 52.516275, 14)).toEqual({ z: 14, x: 8800, y: 5373 });
  });

  it("agrees with the reference slippy-map formula across zooms and places", () => {
    const places = [
      [13.377704, 52.516275],
      [-74.0445, 40.6892],
      [151.2153, -33.8568],
      [0, 0],
      [-179.5, 84.9],
      [178.2, -84.9],
    ] as const;
    for (const [lon, lat] of places) {
      for (const z of [0, 1, 5, 10, 14, 18]) {
        const got = lonLatToTile(lon, lat, z);
        expect({ x: got.x, y: got.y }).toEqual(referenceTile(lon, lat, z));
      }
    }
  });

  it("round-trips fractional tile coordinates back to lon/lat", () => {
    for (const [lon, lat] of [
      [13.377704, 52.516275],
      [-122.4194, 37.7749],
      [151.2153, -33.8568],
    ] as const) {
      const f = lonLatToTileFraction(lon, lat, 14);
      const back = tileFractionToLonLat(f);
      expect(back.lon).toBeCloseTo(lon, 10);
      expect(back.lat).toBeCloseTo(lat, 10);
    }
  });

  it("places pixel centres inside their tile", () => {
    const tile = { z: 14, x: 8800, y: 5373 };
    const nw = tileFractionToLonLat(tile);
    const se = tileFractionToLonLat({ z: 14, x: 8801, y: 5374 });
    const p = tilePixelToLonLat(tile, 0, 0, 256);
    expect(p.lon).toBeGreaterThan(nw.lon);
    expect(p.lat).toBeLessThan(nw.lat);
    const q = tilePixelToLonLat(tile, 255, 255, 256);
    expect(q.lon).toBeLessThan(se.lon);
    expect(q.lat).toBeGreaterThan(se.lat);
    // Centre pixel spacing equals one 256th of the tile in longitude.
    const r = tilePixelToLonLat(tile, 1, 0, 256);
    expect(r.lon - p.lon).toBeCloseTo((se.lon - nw.lon) / 256, 12);
  });

  it("reports ~156 m/px at the equator for z=0/256px", () => {
    expect(tileResolutionMetres(0, 0, 256)).toBeCloseTo(156543.03, 1);
    expect(tileResolutionMetres(0, 14, 256)).toBeCloseTo(156543.03 / 2 ** 14, 4);
  });
});
