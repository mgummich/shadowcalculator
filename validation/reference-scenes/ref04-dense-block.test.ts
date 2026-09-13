/**
 * REF-04 — dense synthetic block: determinism, mid-block shading, wall-clock.
 *
 * A 5x5 grid of 8x8 m, 15 m buildings on 12 m centres (4 m streets). Asserts:
 *   1. determinism — the same input produces byte-for-byte identical output,
 *      including array ordering, on repeated calls (scene.buildings is not
 *      sorted by the caller; `prepareScene` must produce a fixed order itself).
 *   2. a point in the middle of the block is shaded at low sun.
 *   3. wall-clock of one point query and one full-day exposure, logged so the
 *      numbers land in CI output (AGENTS.md "Performance": measured, not
 *      claimed).
 *
 * REF-04b folds in a scratch finding (deleted packages/shadow-cpu/src/_m.test.ts):
 * the documented quantisation-error bound in exposure.ts ("a simple day ... is
 * accurate to +-h, a facade cut by five obstacles to +-2.5h") holds as an
 * assertable invariant across sampling intervals, not just as prose.
 */
import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { enuToLonLat } from "@opensun/geometry";
import { pointExposure, pointSunVisibility } from "@opensun/shadow-cpu";
import { squareBuilding } from "./helpers.js";

const ORIGIN = { lon: 11.5, lat: 48.1 };
const GRID_N = 5; // 5x5 buildings
const SPACING = 12; // metres between building centres
const HALF_SIZE = 4; // 8x8 m footprint
const ROOF_HEIGHT = 15;

function denseBlock(): Scene {
  const buildings = [];
  const offset = ((GRID_N - 1) / 2) * SPACING;
  for (let i = 0; i < GRID_N; i++) {
    for (let j = 0; j < GRID_N; j++) {
      const e = i * SPACING - offset;
      const n = j * SPACING - offset;
      buildings.push(squareBuilding(ORIGIN, `blk-${i}-${j}`, e, n, HALF_SIZE, ROOF_HEIGHT));
    }
  }
  return { origin: ORIGIN, buildings, vegetation: [] };
}

const scene = denseBlock();
// Mid-block point: in the street gap directly north of the centre building
// (e=0), so a due-south ray (which holds e constant, sin(180 deg) ~= 0) runs
// straight into that building's north wall 2 m away instead of threading the
// gap between columns forever.
const midpoint = enuToLonLat(ORIGIN, { e: 0, n: SPACING / 2 });
const observer = { lon: midpoint.lon, lat: midpoint.lat, heightAboveGround: 0 };

describe("REF-04 dense synthetic block", () => {
  it("is deterministic across repeated calls, including ordering", () => {
    const sun = { altitudeRad: (15 * Math.PI) / 180, azimuthRad: Math.PI };
    const a = pointSunVisibility(scene, observer, sun);
    const b = pointSunVisibility(scene, observer, sun);
    expect(a).toEqual(b);

    const request = {
      observer,
      start: Date.UTC(2024, 5, 21, 0, 0, 0),
      end: Date.UTC(2024, 5, 21, 23, 0, 0),
      intervalMinutes: 30,
    };
    const ea = pointExposure(scene, request);
    const eb = pointExposure(scene, request);
    expect(ea).toEqual(eb);
  });

  it("shades the mid-block point at low sun (15 deg, due south)", () => {
    const sun = { altitudeRad: (15 * Math.PI) / 180, azimuthRad: Math.PI };
    const result = pointSunVisibility(scene, observer, sun);
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sunny).toBe(false);
    expect(result.value.occlusion.kind).toBe("building");
  });

  it("measures wall-clock of one point query and one full-day exposure", () => {
    const sun = { altitudeRad: (30 * Math.PI) / 180, azimuthRad: Math.PI };

    const pointStart = performance.now();
    const point = pointSunVisibility(scene, observer, sun);
    const pointMs = performance.now() - pointStart;
    if (!point.ok) throw new Error(point.failure.detail);

    const exposureStart = performance.now();
    const exposure = pointExposure(scene, {
      observer,
      start: Date.UTC(2024, 5, 21, 0, 0, 0),
      end: Date.UTC(2024, 5, 21, 23, 59, 0),
      intervalMinutes: 1,
    });
    const exposureMs = performance.now() - exposureStart;
    if (!exposure.ok) throw new Error(exposure.failure.detail);

    // eslint-disable-next-line no-console
    console.log(
      `REF-04 perf: point query ${pointMs.toFixed(3)} ms, ` +
        `full-day exposure (1 min steps, ${exposure.value.sampleCount} samples) ${exposureMs.toFixed(3)} ms`,
    );
    // Sanity floor only — this is not a performance budget, just proof the
    // measurement ran and produced a real (non-negative, finite) number.
    expect(pointMs).toBeGreaterThanOrEqual(0);
    expect(exposureMs).toBeGreaterThanOrEqual(0);
  });
});

// ---------------------------------------------------------------------------
// REF-04b — exposure sampling-interval error bound (folded in from a deleted
// scratch file per coordinator instruction).
// ---------------------------------------------------------------------------

const CUBE_ORIGIN = { lon: 13.4, lat: 52.5 };
const cubeScene: Scene = {
  origin: CUBE_ORIGIN,
  buildings: [squareBuilding(CUBE_ORIGIN, "cube", 0, 0, 5, 10)], // 10 m cube
  vegetation: [],
};
const WINDOW_START = Date.UTC(2024, 5, 21, 0, 0, 0);
const WINDOW_END = Date.UTC(2024, 5, 21, 23, 59, 0);

const offsets: ReadonlyArray<{ readonly label: string; readonly e: number; readonly n: number }> = [
  { label: "e=0 n=8", e: 0, n: 8 },
  { label: "e=0 n=20", e: 0, n: 20 },
  { label: "e=6 n=8", e: 6, n: 8 },
];

describe("REF-04b exposure sampling-interval error bound", () => {
  for (const { label, e, n } of offsets) {
    it(`${label}: |directSunHours(1 min) - directSunHours(10 min)| <= edges/2 * 10 min`, () => {
      const p = enuToLonLat(CUBE_ORIGIN, { e, n });
      const observerPoint = { lon: p.lon, lat: p.lat, heightAboveGround: 0 };
      const request = { observer: observerPoint, start: WINDOW_START, end: WINDOW_END };

      const fine = pointExposure(cubeScene, { ...request, intervalMinutes: 1 });
      const coarse = pointExposure(cubeScene, { ...request, intervalMinutes: 10 });
      if (!fine.ok) throw new Error(fine.failure.detail);
      if (!coarse.ok) throw new Error(coarse.failure.detail);

      // intervalMinutes is echoed in the result (exposure.ts: "must be displayed").
      expect(fine.value.intervalMinutes).toBe(1);
      expect(coarse.value.intervalMinutes).toBe(10);

      // sunnyIntervals lengths sum exactly to directSunHours, at both resolutions.
      const sumHours = (intervals: readonly { start: number; end: number }[]): number =>
        intervals.reduce((acc, i) => acc + (i.end - i.start) / 3_600_000, 0);
      // Floating-point-only tolerance: interval endpoints and directSunHours are
      // computed from the same integer sample counts via different arithmetic
      // paths (ms accumulation vs. count * intervalMinutes / 60).
      const TOL_HOURS = 1e-9;
      expect(Math.abs(sumHours(fine.value.sunnyIntervals) - fine.value.directSunHours)).toBeLessThan(
        TOL_HOURS,
      );
      expect(Math.abs(sumHours(coarse.value.sunnyIntervals) - coarse.value.directSunHours)).toBeLessThan(
        TOL_HOURS,
      );

      // Documented quantisation bound (exposure.ts module header): each sun/shade
      // edge carries up to h/2 of error at sampling interval h. Edge count comes
      // from the finer (more reliable) run's interval count.
      const edges = fine.value.sunnyIntervals.length * 2;
      const coarseStepMinutes = 10;
      const toleranceHours = (edges / 2) * (coarseStepMinutes / 60);
      const diff = Math.abs(fine.value.directSunHours - coarse.value.directSunHours);
      // eslint-disable-next-line no-console
      console.log(
        `REF-04b ${label}: 1min=${fine.value.directSunHours}h 10min=${coarse.value.directSunHours}h ` +
          `diff=${(diff * 60).toFixed(3)}min edges=${edges} tolerance=${(toleranceHours * 60).toFixed(3)}min`,
      );
      expect(diff).toBeLessThanOrEqual(toleranceHours);
    });
  }
});
