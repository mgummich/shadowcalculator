import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { lonLatToTile, tileKey, tilePixelToLonLat, type DemTile, type ElevationGrid } from "@opensun/terrain";
import { pointExposure, type ExposureRequest } from "./exposure.js";
import type { TerrainInput } from "./scene.js";

// Defect C2 regression: the daily result used to return only
// `prepared.value.limitations` (scene-wide, e.g. "no DEM"), discarding every
// per-sample `visibilityAt` limitation — so a terrain-march truncation found
// at any sample other than `now` never reached the caller. A small DEM tile
// far short of marchTerrainHorizon's 20 km default should truncate at *some*
// point across a full day of samples, and that must show up in the result.
const ZOOM = 14;
const TILE_SIZE = 8;
const home = lonLatToTile(13.377704, 52.516275, ZOOM);
// Pixel centre, away from any tile boundary, so `now` (window start, an
// arbitrary instant) itself does not need neighbouring tiles.
const ORIGIN = tilePixelToLonLat(home, 4, 4, TILE_SIZE);

function singleTileGrid(elevationMetres: number): ElevationGrid {
  const heights = new Float32Array(TILE_SIZE * TILE_SIZE).fill(elevationMetres);
  const tiles = new Map<string, DemTile>([[tileKey(home.x, home.y), { width: TILE_SIZE, height: TILE_SIZE, heights }]]);
  return { zoom: ZOOM, tileSize: TILE_SIZE, tiles };
}

const FLAT_SCENE: Scene = { origin: ORIGIN, buildings: [], vegetation: [] };
const terrain: TerrainInput = { grid: singleTileGrid(500) };

// A full UTC day at ~13.4E: the sun is up for a good stretch of it, so the
// sample loop marches terrain at many azimuths, not just at `now`.
const DAY_START = Date.UTC(2024, 2, 20, 0, 0, 0);
const DAY_END = DAY_START + 24 * 3_600_000;

describe("pointExposure: per-sample limitations (Defect C2 regression)", () => {
  it("surfaces a terrain-truncation limitation found only during the sample loop, not at `now`", () => {
    const request: ExposureRequest = {
      observer: { lon: ORIGIN.lon, lat: ORIGIN.lat, heightAboveGround: 1.6 },
      start: DAY_START,
      end: DAY_END,
      intervalMinutes: 30,
      // `now` = midnight local-ish: sun below horizon, so the `now` sample
      // never runs marchTerrainHorizon at all. Any truncation in the result
      // must have come from the sample loop.
      now: DAY_START,
      terrain,
    };
    const r = pointExposure(FLAT_SCENE, request);
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.sunnyNow).toBe(false);
    const truncation = r.value.limitations.find(
      (f) => f.kind === "data-limitation" && f.detail.includes("truncated"),
    );
    expect(truncation).toBeDefined();
    expect(truncation?.detail).toContain("of 20000 m requested");
  });

  // Defect D2 regression: truncation used to key on `kind:detail`, but the
  // marched distance (and the missing-tile id inside `detail`) both vary per
  // azimuth, so nothing de-duplicated it — a full day produced one <li> per
  // truncated sample. Must collapse to exactly one limitation.
  it("collapses many per-azimuth terrain truncations into one limitation", () => {
    const request: ExposureRequest = {
      observer: { lon: ORIGIN.lon, lat: ORIGIN.lat, heightAboveGround: 1.6 },
      start: DAY_START,
      end: DAY_END,
      intervalMinutes: 30,
      now: DAY_START,
      terrain,
    };
    const r = pointExposure(FLAT_SCENE, request);
    if (!r.ok) throw new Error(r.failure.detail);
    const truncations = r.value.limitations.filter(
      (f): f is Extract<typeof f, { kind: "data-limitation" }> =>
        f.kind === "data-limitation" && f.marchedMetres !== undefined,
    );
    expect(truncations).toHaveLength(1);
    const f = truncations[0];
    if (f === undefined) throw new Error("expected one truncation");
    // Small single-tile grid (see singleTileGrid above): the march always
    // truncates at the same distance off this tiny grid, so the minimum
    // marched distance is that same fixed value, and the count is > 1
    // because it happens at many azimuths across the day.
    expect(f.marchedMetres).toBeGreaterThanOrEqual(0);
    expect(f.maxDistanceMetres).toBe(20000);
    expect(f.detail).toMatch(/at \d+ of \d+ samples/);
    const match = /at (\d+) of (\d+) samples/.exec(f.detail);
    expect(match).not.toBeNull();
    expect(Number(match?.[1])).toBeGreaterThan(1);
  });

  it("limitations are deterministic across repeated calls (stable order)", () => {
    const request: ExposureRequest = {
      observer: { lon: ORIGIN.lon, lat: ORIGIN.lat, heightAboveGround: 1.6 },
      start: DAY_START,
      end: DAY_END,
      intervalMinutes: 30,
      terrain,
    };
    const a = pointExposure(FLAT_SCENE, request);
    const b = pointExposure(FLAT_SCENE, request);
    if (!a.ok || !b.ok) throw new Error("expected ok");
    expect(a.value.limitations).toEqual(b.value.limitations);
  });
});
