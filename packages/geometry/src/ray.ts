import { EPS_DIR, EPS_LENGTH } from "./epsilon.js";
import { pointInPolygon } from "./polygon.js";
import type { Prism, Ring, Vec2, Vec3 } from "./types.js";

/** Result of a ray cast. `t` is the distance along the ray in metres (direction must be unit). */
export type RayHit =
  | { readonly kind: "hit"; readonly t: number }
  | { readonly kind: "miss" };

/** 2D ray hit, additionally reporting where on the segment it landed (s in [0,1]). */
export type RaySegmentHit =
  | { readonly kind: "hit"; readonly t: number; readonly s: number }
  | { readonly kind: "miss" };

/**
 * 2D ray (origin + t * dir, t >= 0) against segment a-b.
 *
 * `dir` must be unit length for `t` to be a distance in metres. A ray parallel
 * to the segment misses, including the collinear-overlap case: an infinitely
 * thin grazing contact carries no occlusion and reporting it would make results
 * depend on round-off.
 */
export function rayVsSegment2d(
  origin: Vec2,
  dir: Vec2,
  a: Vec2,
  b: Vec2,
): RaySegmentHit {
  const se = b.e - a.e;
  const sn = b.n - a.n;
  // Component of the segment across the ray: metres, so EPS_LENGTH applies.
  const den = se * -dir.n + sn * dir.e;
  if (Math.abs(den) < EPS_LENGTH) return { kind: "miss" };
  const oe = origin.e - a.e;
  const on = origin.n - a.n;
  const t = (se * on - sn * oe) / den;
  const s = (oe * -dir.n + on * dir.e) / den;
  // t is metres; s is the normalised segment parameter, so its EPS_LENGTH slack
  // corresponds to EPS_LENGTH * |segment| metres of overshoot.
  if (t < -EPS_LENGTH) return { kind: "miss" };
  if (s < -EPS_LENGTH || s > 1 + EPS_LENGTH) return { kind: "miss" };
  return { kind: "hit", t: Math.max(t, 0), s };
}

/**
 * 3D ray against a vertical prism (footprint extruded from baseHeight to roofHeight).
 *
 * `dir` must be a unit ENU vector; the returned `t` is a distance in metres.
 * Returns the NEAREST boundary intersection with t >= 0, which means:
 * - origin outside the solid: the entry face;
 * - origin strictly inside the solid: the exit face (still a hit — an observer
 *   inside a building is occluded);
 * - origin inside a courtyard (a hole): the nearest inward-facing wall;
 * - ray parallel to a wall: that wall is skipped, other faces still tested;
 * - ray hitting the roof or base plane: tested as a horizontal plane clipped by
 *   the footprint (pointInPolygon, so holes are respected);
 * - horizontal ray exactly in the roof plane: the plane tests are skipped
 *   (parallel) and the walls produce the hit.
 *
 * On-boundary contract. An origin lying ON a face (within EPS_LENGTH) is treated
 * as leaving the solid, not entering it:
 * - standing on the roof and looking upwards (dir.u > 0) does NOT hit the roof,
 *   so a rooftop sun-visibility query is not occluded by its own building;
 * - standing on the base plane and looking downwards likewise does not hit the
 *   base. Looking the other way (into the solid) still returns t = 0.
 * A wall face needs no such rule: a ray leaving a wall outwards misses the
 * segment on the far side, and one entering it correctly returns t = 0.
 *
 * Faces are enumerated in a fixed order (outer ring, then holes in order, then
 * roof, then base) and combined by min, so the result is deterministic and
 * independent of that order.
 */
export function rayVsPrism(origin: Vec3, dir: Vec3, prism: Prism): RayHit {
  const o2: Vec2 = { e: origin.e, n: origin.n };
  const d2: Vec2 = { e: dir.e, n: dir.n };
  const { baseHeight, roofHeight } = prism;
  let best = Number.POSITIVE_INFINITY;

  const walls = (ring: Ring): void => {
    for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
      const a = ring[j]!;
      const b = ring[i]!;
      const hit = rayVsSegment2d(o2, d2, a, b);
      if (hit.kind === "miss") continue;
      const u = origin.u + hit.t * dir.u;
      if (u < baseHeight - EPS_LENGTH || u > roofHeight + EPS_LENGTH) continue;
      if (hit.t < best) best = hit.t;
    }
  };

  walls(prism.footprint.outer);
  for (const hole of prism.footprint.holes) walls(hole);

  const horizontalPlane = (height: number): void => {
    const t = (height - origin.u) / dir.u;
    if (t < -EPS_LENGTH || t >= best) return;
    const p: Vec2 = { e: origin.e + t * dir.e, n: origin.n + t * dir.n };
    if (pointInPolygon(prism.footprint, p)) best = Math.max(t, 0);
  };

  // dir.u is a component of a unit vector: dimensionless, so EPS_DIR applies.
  if (Math.abs(dir.u) >= EPS_DIR) {
    const onRoof = Math.abs(origin.u - roofHeight) < EPS_LENGTH;
    const onBase = Math.abs(origin.u - baseHeight) < EPS_LENGTH;
    if (!onRoof || dir.u < 0) horizontalPlane(roofHeight);
    if (!onBase || dir.u > 0) horizontalPlane(baseHeight);
  }

  if (!Number.isFinite(best)) return { kind: "miss" };
  return { kind: "hit", t: best };
}
