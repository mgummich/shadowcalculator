/**
 * Point sun visibility — the authoritative CPU reference.
 *
 * Test order is fixed: sun below horizon, then terrain horizon, then buildings,
 * then vegetation. Buildings are opaque and short-circuit on the first hit in
 * ascending-id order; vegetation is semi-transparent, so every canopy on the
 * beam contributes and their transmissions multiply.
 *
 * Altitudes here are GEOMETRIC (no refraction), matching `@opensun/solar`.
 */
import { ok, type Failure, type Result, type Scene } from "@opensun/data-model";
import { rayVsPrism, type Vec3 } from "@opensun/geometry";
import { getSunPosition } from "@opensun/solar";
import { isSunBlockedByTerrain, marchTerrainHorizon } from "@opensun/terrain";
import { lonLatToEnu } from "@opensun/geometry";
import {
  groundElevation,
  prepareScene,
  type Observer,
  type PreparedScene,
  type TerrainInput,
} from "./scene.js";

/**
 * Fraction of the direct beam below which a point is called shaded.
 *
 * Occlusion is not boolean — a canopy passing 5 % of the beam is neither sun nor
 * shade — but callers, UIs and daily totals need a boolean. The rule here: a
 * point is `sunny` when the direct beam reaching it is at least HALF of the
 * unobstructed beam. Half is a choice, not a physical constant: it is the
 * mid-point of the transmission range, so it splits "mostly lit" from "mostly
 * shaded" without favouring either. `attenuation` is returned alongside so a
 * caller can apply its own threshold, or use the continuous value directly.
 */
export const SUNNY_TRANSMISSION_THRESHOLD = 0.5;

/** Sun angles in radians; azimuth 0 = north, clockwise. */
export type SunAngles = { readonly altitudeRad: number; readonly azimuthRad: number };

/**
 * When to evaluate: UTC epoch milliseconds, or explicit sun angles.
 *
 * Explicit angles exist so a reference case can be stated exactly ("sun at 45°
 * due south") instead of being approximated by hunting for a timestamp.
 */
export type When = number | SunAngles;

/** What stopped the beam. `clear` and `sun-below-horizon` are not occlusions. */
export type Occlusion =
  | { readonly kind: "sun-below-horizon" }
  | { readonly kind: "clear" }
  | { readonly kind: "terrain"; readonly horizonAltitudeRad: number }
  | { readonly kind: "building"; readonly obstacleId: string }
  | { readonly kind: "vegetation"; readonly obstacleIds: readonly string[] };

export type PointVisibility = {
  /** `attenuation >= SUNNY_TRANSMISSION_THRESHOLD` and the sun is above the horizon. */
  readonly sunny: boolean;
  /** Fraction of the direct beam reaching the observer, 0..1. */
  readonly attenuation: number;
  readonly sun: SunAngles;
  readonly occlusion: Occlusion;
  /** Everything the answer could not account for. Never empty-by-omission. */
  readonly limitations: readonly Failure[];
};

/** Unit ENU vector towards the sun. Same convention as `getSunPosition`. */
export function sunDirectionENU(sun: SunAngles): Vec3 {
  const c = Math.cos(sun.altitudeRad);
  return {
    e: c * Math.sin(sun.azimuthRad),
    n: c * Math.cos(sun.azimuthRad),
    u: Math.sin(sun.altitudeRad),
  };
}

/** Resolve `When` to sun angles for this observer. */
export function resolveSun(observer: Observer, when: When): SunAngles {
  if (typeof when !== "number") return when;
  const p = getSunPosition({
    latitude: observer.lat,
    longitude: observer.lon,
    timestamp: when,
  });
  return { altitudeRad: p.altitude, azimuthRad: p.azimuth };
}

/** Observer position in the scene ENU frame, with its vertical datum resolved. */
export function observerPosition(
  scene: Scene,
  observer: Observer,
  terrain: TerrainInput | undefined,
): Result<Vec3> {
  const ground = groundElevation(terrain, observer.lon, observer.lat);
  if (!ground.ok) return ground;
  const enu = lonLatToEnu(scene.origin, { lon: observer.lon, lat: observer.lat });
  return ok({ e: enu.e, n: enu.n, u: ground.value + observer.heightAboveGround });
}

/**
 * Visibility from an already-prepared scene. Used by the temporal loop so the
 * scene is reduced to prisms once rather than once per time sample.
 */
export function visibilityAt(
  prepared: PreparedScene,
  origin: Vec3,
  observer: Observer,
  sun: SunAngles,
  terrain?: TerrainInput,
): Result<PointVisibility> {
  let limitations = prepared.limitations;
  const done = (occlusion: Occlusion, attenuation: number): Result<PointVisibility> =>
    ok({
      sunny: attenuation >= SUNNY_TRANSMISSION_THRESHOLD,
      attenuation,
      sun,
      occlusion,
      limitations,
    });

  if (sun.altitudeRad <= 0) return done({ kind: "sun-below-horizon" }, 0);

  if (terrain !== undefined) {
    const horizon = marchTerrainHorizon(terrain.grid, {
      lon: observer.lon,
      lat: observer.lat,
      heightAboveGround: observer.heightAboveGround,
      azimuthRad: sun.azimuthRad,
      ...(terrain.stepMetres === undefined ? {} : { stepMetres: terrain.stepMetres }),
      ...(terrain.maxDistanceMetres === undefined
        ? {}
        : { maxDistanceMetres: terrain.maxDistanceMetres }),
    });
    if (!horizon.ok) return horizon;
    // The march may have stopped short of the requested distance because it
    // walked off DEM coverage. That is not a failure of this query — the
    // horizon within coverage is still valid — but the caller must be able to
    // see that terrain beyond the marched distance is unknown, not clear.
    if (horizon.value.truncation !== undefined) {
      limitations = [...limitations, horizon.value.truncation];
    }
    if (isSunBlockedByTerrain(horizon.value, sun.altitudeRad)) {
      return done(
        { kind: "terrain", horizonAltitudeRad: horizon.value.horizonAltitudeRad },
        0,
      );
    }
  }

  const dir = sunDirectionENU(sun);
  for (const b of prepared.buildings) {
    for (const prism of b.prisms) {
      if (rayVsPrism(origin, dir, prism).kind === "hit") {
        return done({ kind: "building", obstacleId: b.id }, 0);
      }
    }
  }

  const hitIds: string[] = [];
  let attenuation = 1;
  for (const v of prepared.vegetation) {
    for (const prism of v.prisms) {
      if (rayVsPrism(origin, dir, prism).kind === "hit") {
        hitIds.push(v.id);
        attenuation *= v.transmission;
        break;
      }
    }
  }
  if (hitIds.length > 0) return done({ kind: "vegetation", obstacleIds: hitIds }, attenuation);
  return done({ kind: "clear" }, 1);
}

/** Is the sun visible from this point at this time? See the module header. */
export function pointSunVisibility(
  scene: Scene,
  observer: Observer,
  when: When,
  terrain?: TerrainInput,
): Result<PointVisibility> {
  const prepared = prepareScene(scene, terrain);
  if (!prepared.ok) return prepared;
  const origin = observerPosition(scene, observer, terrain);
  if (!origin.ok) return origin;
  return visibilityAt(
    prepared.value,
    origin.value,
    observer,
    resolveSun(observer, when),
    terrain,
  );
}
