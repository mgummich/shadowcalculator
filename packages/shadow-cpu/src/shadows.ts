/**
 * Instantaneous projected shadows on a horizontal plane.
 *
 * Headless and numerical: every piece is an ENU polygon in the scene frame, so
 * the renderer consumes this, it never defines it. No boolean union is done —
 * see `projectPrismShadow` for why the union of pieces is the representation.
 *
 * Vegetation casts a shadow like a building here; its `transmission` travels
 * with the entry so the consumer can shade it partially instead of treating the
 * canopy as opaque.
 */
import { ok, type Failure, type Result, type Scene } from "@opensun/data-model";
import type { PrismShadow } from "@opensun/geometry";
import { projectPrismShadow } from "@opensun/geometry";
import { groundElevation, prepareScene, type ObstacleClass, type TerrainInput } from "./scene.js";
import { resolveSun, sunDirectionENU, type SunAngles, type When } from "./visibility.js";

export type ObstacleShadow = {
  readonly obstacleId: string;
  readonly obstacleClass: ObstacleClass;
  /** 0 for a building; the canopy's direct transmission for vegetation. */
  readonly transmission: number;
  /** One entry per prism — a MultiPolygon footprint yields several. */
  readonly shadow: PrismShadow;
};

export type SceneShadows = {
  readonly sun: SunAngles;
  /** Height of the shadow plane in the scene's vertical datum, metres. */
  readonly planeHeight: number;
  /** Sorted by obstacle id, then by prism order within an obstacle. */
  readonly shadows: readonly ObstacleShadow[];
  readonly limitations: readonly Failure[];
};

/**
 * Project every obstacle in `scene` onto the horizontal plane `planeHeight`
 * (metres in the scene's vertical datum). Obstacles whose shadow does not
 * reach the plane, and a sun at or below the projection's altitude floor,
 * come back as `kind: "none"` pieces carrying the reason; nothing is silently
 * dropped.
 *
 * `planeHeight` default: ground elevation at `scene.origin` — the SAME datum
 * `prepareScene` used to place every obstacle's `baseHeight`/`roofHeight` (0
 * when no DEM is supplied). Obstacles are prism heights above real ground
 * (see scene.ts), so the shadow plane must sit on that same ground, not at 0,
 * or every shadow is offset by (groundElevation - 0) / tan(altitude) — tens to
 * hundreds of metres with a DEM. An explicitly passed `planeHeight` always
 * wins over this default.
 *
 * Remaining limitation: this is still ONE flat plane at one elevation. On a
 * sloped scene the shadow is only correct where the ground equals that
 * elevation; elsewhere it lands at the wrong height. Reported in `limitations`
 * whenever a DEM is supplied.
 */
export function projectedShadows(
  scene: Scene,
  when: When,
  options: {
    readonly planeHeight?: number;
    /** Needed only to place obstacle heights on real ground. */
    readonly terrain?: TerrainInput;
    /** Observer location used to evaluate the sun when `when` is a timestamp. */
    readonly at?: { readonly lon: number; readonly lat: number };
  } = {},
): Result<SceneShadows> {
  const prepared = prepareScene(scene, options.terrain);
  if (!prepared.ok) return prepared;
  const originGround = groundElevation(options.terrain, scene.origin.lon, scene.origin.lat);
  if (!originGround.ok) return originGround;
  const planeHeight = options.planeHeight ?? originGround.value;
  const where = options.at ?? scene.origin;
  const sun = resolveSun({ ...where, heightAboveGround: 0 }, when);
  const dir = sunDirectionENU(sun);

  const shadows: ObstacleShadow[] = [];
  for (const o of [...prepared.value.buildings, ...prepared.value.vegetation].sort((a, b) =>
    a.id < b.id ? -1 : a.id > b.id ? 1 : 0,
  )) {
    for (const prism of o.prisms) {
      shadows.push({
        obstacleId: o.id,
        obstacleClass: o.obstacleClass,
        transmission: o.transmission,
        shadow: projectPrismShadow(prism, dir, planeHeight),
      });
    }
  }
  const limitations = prepared.value.hasTerrain
    ? [
        ...prepared.value.limitations,
        {
          kind: "data-limitation" as const,
          detail:
            `shadows are projected onto one flat plane at ${planeHeight.toFixed(2)} m` +
            (options.planeHeight === undefined ? " (ground elevation at the scene origin)" : "") +
            "; on sloped terrain the shadow lands at the wrong height away from the origin",
        },
      ]
    : prepared.value.limitations;
  return ok({ sun, planeHeight, shadows, limitations });
}
