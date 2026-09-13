import { err, ok, type Failure, type Result } from "@opensun/data-model";
import { enuToLonLat } from "@opensun/geometry";
import { type ElevationGrid, sampleElevation } from "./grid.js";

/** Mean Earth radius, metres (IUGG R1). */
export const EARTH_RADIUS_M = 6371008.8;

/**
 * Standard atmospheric refraction coefficient for geodetic levelling. Refraction
 * bends the ray downwards, so distant terrain appears higher than geometry alone
 * suggests; the usual first-order treatment keeps the flat-Earth-plus-drop model
 * and shrinks the drop by (1 - k).
 */
export const DEFAULT_REFRACTION_COEFFICIENT = 0.13;

/**
 * How far a point at horizontal distance `d` falls below the observer's tangent
 * plane: (1 - k) * d^2 / (2R). Not decorative — measured with k = 0.13:
 *
 *   1 km   0.068 m   (0.0785 m with k = 0)
 *   10 km  6.83 m    (7.848 m)
 *   50 km  170.7 m   (196.2 m)
 *
 * At 10 km that is ~0.04 deg of apparent altitude and at 50 km ~0.20 deg — the
 * same order as the sun's own 0.53 deg disc, so ignoring it mis-times sunrise
 * over distant ridges. Below ~2 km it is under 0.3 m and irrelevant.
 */
export function curvatureDrop(
  distanceMetres: number,
  refractionCoefficient: number = DEFAULT_REFRACTION_COEFFICIENT,
): number {
  return ((1 - refractionCoefficient) * distanceMetres * distanceMetres) / (2 * EARTH_RADIUS_M);
}

export type HorizonMarchOptions = {
  /** Observer position, WGS84 degrees. */
  readonly lon: number;
  readonly lat: number;
  /** Eye height above the ground surface, metres. */
  readonly heightAboveGround: number;
  /** Direction to look, radians clockwise from north (0 = N, pi/2 = E). */
  readonly azimuthRad: number;
  /** Default 20000 m. */
  readonly maxDistanceMetres?: number;
  /** Default 30 m. */
  readonly stepMetres?: number;
  /**
   * Earth curvature + refraction correction. Default true with k = 0.13.
   * Set false only to compare against a flat-Earth reference.
   */
  readonly applyCurvature?: boolean;
  /** Default 0.13. Ignored when `applyCurvature` is false. */
  readonly refractionCoefficient?: number;
};

export type TerrainHorizon = {
  /**
   * Apparent altitude of the highest terrain in this azimuth, radians above the
   * observer's horizontal. Negative when all terrain is below the observer.
   */
  readonly horizonAltitudeRad: number;
  /** Horizontal distance to the sample that set the horizon, metres. */
  readonly horizonDistanceMetres: number;
  /** Observer eye elevation above the DEM datum, metres. */
  readonly observerElevationMetres: number;
  /** Sampling parameters actually used — always reported (AGENTS.md). */
  readonly stepMetres: number;
  readonly maxDistanceMetres: number;
  readonly sampleCount: number;
  readonly applyCurvature: boolean;
  readonly refractionCoefficient: number;
  /**
   * Present when the march stopped short of `maxDistanceMetres` because it
   * walked off DEM coverage (a hole or the edge of the loaded grid), rather
   * than a malformed grid. The horizon above is computed only from what WAS
   * marched — beyond this point the terrain is unknown, not clear.
   */
  readonly truncation?: Failure;
};

/**
 * March the terrain outward from the observer along one azimuth and return the
 * terrain horizon there.
 *
 * Deterministic: samples run at d = step, 2*step, ... <= maxDistance, in that
 * order, with no clock and no randomness. A sample falling off DEM coverage (a
 * hole, or past the edge of the loaded grid) is not a malformed march: it is a
 * known limit of the data, so the march STOPS there and returns the horizon
 * computed from what WAS marched, with `truncation` reporting the distance
 * actually marched vs `maxDistanceMetres` requested. Terrain beyond that point
 * is unknown — never treated as "no obstruction". A genuinely malformed grid
 * (mismatched tile size) still fails the whole march with `err`.
 *
 * Near field: the first sample is at d = stepMetres, so terrain closer than one
 * step is invisible — a 100 m wall 15 m away is not seen at the default 30 m
 * step. This is not clamped, because a DEM has nothing to say at that range
 * either (global DEM postings are 10-30 m, and the grid here is bilinear over
 * those postings); near obstacles belong in the building/vegetation path, not
 * the terrain horizon. If the terrain itself matters within a few tens of
 * metres, pass a smaller stepMetres and a DEM fine enough to carry it.
 *
 * Defaults: step 30 m, max distance 20 km. 30 m is the native posting of the
 * usual global DEMs (SRTM/Copernicus, and Terrarium at z=12-13 near 45 deg), so
 * a finer step only re-interpolates the same data. 20 km is where the march
 * stops paying for itself: terrain there must stand ~350 m above the observer
 * (plus 27 m of curvature drop) to reach even 1 deg of altitude, which only
 * alpine relief does — raise it for mountain sites, and get ~670 samples per
 * azimuth at the default step.
 */
export function marchTerrainHorizon(
  grid: ElevationGrid,
  options: HorizonMarchOptions,
): Result<TerrainHorizon> {
  const stepMetres = options.stepMetres ?? 30;
  const maxDistanceMetres = options.maxDistanceMetres ?? 20000;
  const applyCurvature = options.applyCurvature ?? true;
  const refractionCoefficient =
    options.refractionCoefficient ?? DEFAULT_REFRACTION_COEFFICIENT;
  if (!(stepMetres > 0) || !(maxDistanceMetres > 0)) {
    return err({
      kind: "malformed-input",
      detail: `stepMetres and maxDistanceMetres must be > 0, got ${stepMetres} and ${maxDistanceMetres}`,
    });
  }

  const ground = sampleElevation(grid, options.lon, options.lat);
  if (!ground.ok) return ground;
  const eye = ground.value + options.heightAboveGround;

  const origin = { lon: options.lon, lat: options.lat };
  const sinAz = Math.sin(options.azimuthRad);
  const cosAz = Math.cos(options.azimuthRad);

  let horizonAltitudeRad = -Math.PI / 2;
  let horizonDistanceMetres = 0;
  let sampleCount = 0;
  // Integer index, not an accumulator: d must land exactly on step, 2*step, ...
  // so the sample set is reproducible and the last sample is never lost to drift.
  for (let i = 1; i * stepMetres <= maxDistanceMetres; i++) {
    const d = i * stepMetres;
    const p = enuToLonLat(origin, { e: sinAz * d, n: cosAz * d });
    const h = sampleElevation(grid, p.lon, p.lat);
    if (!h.ok) {
      // Off DEM coverage is a data limitation, not malformed input: stop the
      // march here and report honestly what was and wasn't seen. A genuinely
      // malformed tile (kind !== "data-limitation") still fails the march.
      if (h.failure.kind !== "data-limitation") return h;
      const marchedMetres = (i - 1) * stepMetres;
      return ok({
        horizonAltitudeRad,
        horizonDistanceMetres,
        observerElevationMetres: eye,
        stepMetres,
        maxDistanceMetres,
        sampleCount,
        applyCurvature,
        refractionCoefficient,
        truncation: {
          kind: "data-limitation",
          detail:
            `terrain horizon march truncated at ${marchedMetres} m of ${maxDistanceMetres} m ` +
            `requested (${h.failure.detail})`,
          marchedMetres,
          maxDistanceMetres,
        },
      });
    }
    sampleCount++;
    const drop = applyCurvature ? curvatureDrop(d, refractionCoefficient) : 0;
    const alt = Math.atan2(h.value - drop - eye, d);
    if (alt > horizonAltitudeRad) {
      horizonAltitudeRad = alt;
      horizonDistanceMetres = d;
    }
  }
  if (sampleCount === 0) {
    return err({
      kind: "malformed-input",
      detail: `stepMetres ${stepMetres} exceeds maxDistanceMetres ${maxDistanceMetres}`,
    });
  }
  return ok({
    horizonAltitudeRad,
    horizonDistanceMetres,
    observerElevationMetres: eye,
    stepMetres,
    maxDistanceMetres,
    sampleCount,
    applyCurvature,
    refractionCoefficient,
  });
}

/** True when terrain hides a sun at this altitude (radians above horizontal). */
export function isSunBlockedByTerrain(horizon: TerrainHorizon, sunAltitudeRad: number): boolean {
  return sunAltitudeRad <= horizon.horizonAltitudeRad;
}

