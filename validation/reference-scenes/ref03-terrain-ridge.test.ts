/**
 * REF-03 — synthetic terrain ridge, no buildings.
 *
 * Builds a single-tile ElevationGrid by hand: flat ground out to ~480 m south
 * of the observer, then a 500 m-high plateau ("ridge") beyond that. The near
 * edge of the plateau sits close enough (~500 m) to its own height that the
 * terrain horizon there is roughly atan(500/500) = 45 deg (curvature/refraction
 * drop at this range is ~0.02 m, negligible). A sun at 30 deg due south must be
 * blocked by the ridge; a sun at 60 deg must clear it. No buildings/vegetation
 * are in the scene, so the only possible occlusions are "terrain" or "clear".
 *
 * Pixel placement uses the library's own `enuToLonLat` / `lonLatToTileFraction`
 * (the same functions `marchTerrainHorizon` uses internally) so the synthetic
 * grid is geometrically consistent with the march, without hand-computing
 * Web Mercator pixel math by hand.
 */
import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { enuToLonLat } from "@opensun/geometry";
import { pointSunVisibility } from "@opensun/shadow-cpu";
import {
  lonLatToTileFraction,
  sampleElevation,
  tileKey,
  tilePixelToLonLat,
  type DemTile,
  type ElevationGrid,
} from "@opensun/terrain";

const ZOOM = 13;
const TILE_SIZE = 256;
const TILE_X = 4096;
const TILE_Y = 4096;
const OBSERVER_PX = 128;
const OBSERVER_PY = 128;

const OBSERVER = tilePixelToLonLat({ z: ZOOM, x: TILE_X, y: TILE_Y }, OBSERVER_PX, OBSERVER_PY, TILE_SIZE);

const RIDGE_START_M = 480; // distance south of the observer where the plateau begins
const RIDGE_HEIGHT_M = 500; // -> horizon ~atan(500/500) = 45 deg at the near edge

// Find which tile row the ridge start falls on by reusing the same ENU/tile
// maths marchTerrainHorizon uses (azimuth 180 = due south => pure -n offset).
const ridgePoint = enuToLonLat(OBSERVER, { e: 0, n: -RIDGE_START_M });
const ridgeFraction = lonLatToTileFraction(ridgePoint.lon, ridgePoint.lat, ZOOM);
const ridgeGlobalPixelY = ridgeFraction.y * TILE_SIZE;
const RIDGE_START_ROW = Math.round(ridgeGlobalPixelY - TILE_Y * TILE_SIZE);

const heights = new Float32Array(TILE_SIZE * TILE_SIZE);
for (let row = 0; row < TILE_SIZE; row++) {
  const h = row >= RIDGE_START_ROW ? RIDGE_HEIGHT_M : 0;
  for (let col = 0; col < TILE_SIZE; col++) heights[row * TILE_SIZE + col] = h;
}
const tile: DemTile = { width: TILE_SIZE, height: TILE_SIZE, heights };
const grid: ElevationGrid = {
  zoom: ZOOM,
  tileSize: TILE_SIZE,
  tiles: new Map([[tileKey(TILE_X, TILE_Y), tile]]),
};

const scene: Scene = { origin: OBSERVER, buildings: [], vegetation: [] };
const observer = { ...OBSERVER, heightAboveGround: 0 };
// Keep the march well inside the single hand-built tile (tile edge is ~4.9 km
// at zoom 13/equator-ish latitudes; 1000 m is comfortably inside).
const terrain = { grid, stepMetres: 20, maxDistanceMetres: 1000 };

describe("REF-03 synthetic terrain ridge", () => {
  it("observer's own ground and the plateau front are placed where expected", () => {
    const groundAtObserver = sampleElevation(grid, OBSERVER.lon, OBSERVER.lat);
    if (!groundAtObserver.ok) throw new Error(groundAtObserver.failure.detail);
    expect(groundAtObserver.value).toBe(0);
    // Sanity: the ridge row must land inside the tile, south of the observer.
    expect(RIDGE_START_ROW).toBeGreaterThan(OBSERVER_PY);
    expect(RIDGE_START_ROW).toBeLessThan(TILE_SIZE);
  });

  it("30 deg sun due south is blocked by the ridge (occlusion kind terrain)", () => {
    const sun = { altitudeRad: (30 * Math.PI) / 180, azimuthRad: Math.PI };
    const result = pointSunVisibility(scene, observer, sun, terrain);
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sunny).toBe(false);
    expect(result.value.occlusion.kind).toBe("terrain");
  });

  it("60 deg sun due south clears the ridge (no terrain occlusion)", () => {
    const sun = { altitudeRad: (60 * Math.PI) / 180, azimuthRad: Math.PI };
    const result = pointSunVisibility(scene, observer, sun, terrain);
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sunny).toBe(true);
    expect(result.value.occlusion.kind).toBe("clear");
  });
});
