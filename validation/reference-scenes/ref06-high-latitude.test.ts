/**
 * REF-06 — high latitude (Tromso-like, 69.65 N): polar day and polar night.
 *
 * No obstacles: this exercises only `getSunPosition` through `pointExposure`'s
 * sampling loop, not the occlusion machinery. Samples run at 24 fixed hourly
 * marks (00:00..23:00 UTC), so if every sample is sunny the midpoint-rule sum
 * is exactly 24 * 1 h = 24 h (see exposure.ts: "a run of n sunny samples
 * becomes one interval of exactly n*h").
 */
import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { pointExposure } from "@opensun/shadow-cpu";

const ORIGIN = { lon: 18.96, lat: 69.65 }; // Tromso-like
const scene: Scene = { origin: ORIGIN, buildings: [], vegetation: [] };
const observer = { lon: ORIGIN.lon, lat: ORIGIN.lat, heightAboveGround: 0 };

/** 24 hourly samples covering one UTC day, 00:00..23:00. */
function dayWindow(year: number, monthIndex: number, day: number) {
  return {
    start: Date.UTC(year, monthIndex, day, 0, 0, 0),
    end: Date.UTC(year, monthIndex, day, 23, 0, 0),
    intervalMinutes: 60,
  };
}

describe("REF-06 high latitude", () => {
  it("polar day near the summer solstice: sun above horizon for every sample, directSunHours 24", () => {
    const result = pointExposure(scene, { observer, ...dayWindow(2024, 5, 21) }); // 2024-06-21
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sampleCount).toBe(24);
    expect(result.value.belowHorizonSamples).toBe(0);
    expect(result.value.directSunHours).toBe(24);
  });

  it("polar night near the winter solstice: directSunHours 0, sunnyIntervals empty", () => {
    const result = pointExposure(scene, { observer, ...dayWindow(2024, 11, 21) }); // 2024-12-21
    if (!result.ok) throw new Error(result.failure.detail);
    expect(result.value.sampleCount).toBe(24);
    expect(result.value.belowHorizonSamples).toBe(24);
    expect(result.value.directSunHours).toBe(0);
    expect(result.value.sunnyIntervals).toEqual([]);
  });
});
