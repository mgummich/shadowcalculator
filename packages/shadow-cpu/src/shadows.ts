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
import { prepareScene, type ObstacleClass, type TerrainInput } from "./scene.js";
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
 * (metres in the scene's vertical datum — 0 is the shared datum when no DEM is
 * supplied). Obstacles whose shadow does not reach the plane, and a sun at or
 * below the projection's altitude floor, come back as `kind: "none"` pieces
 * carrying the reason; nothing is silently dropped.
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
  const planeHeight = options.planeHeight ?? 0;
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
  return ok({ sun, planeHeight, shadows, limitations: prepared.value.limitations });
}
