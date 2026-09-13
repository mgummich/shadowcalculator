import { EPS_LENGTH, EPS_PARALLEL } from "./epsilon.js";
import { pointInPolygon } from "./polygon.js";
import type { Prism, Vec2, Vec3 } from "./types.js";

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
  // Perpendicular of dir, so den is the component of the segment across the ray.
  const den = se * -dir.n + sn * dir.e;
  if (Math.abs(den) < EPS_PARALLEL) return { kind: "miss" };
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
 * Returns the nearest boundary intersection with t >= 0, which means:
 * - ray starting outside: the entry face;
 * - ray starting strictly inside the solid: the exit face (still a hit — an
 *   observer inside a building is occluded);
 * - ray parallel to a wall: that wall is skipped, other faces still tested;
 * - ray hitting the roof or base plane: tested as a horizontal plane clipped by
 *   the footprint (pointInPolygon, so holes are respected);
 * - horizontal ray exactly in the roof plane: the roof/base plane tests are
 *   skipped (parallel) and the walls produce the hit.
 *
 * Faces are enumerated in a fixed order (outer ring, then holes in order, then
 * roof, then base) and combined by min, so the result is deterministic.
 */
export function rayVsPrism(origin: Vec3, dir: Vec3, prism: Prism): RayHit {
  const o2: Vec2 = { e: origin.e, n: origin.n };
  const d2: Vec2 = { e: dir.e, n: dir.n };
  const { baseHeight, roofHeight } = prism;
  let best = Number.POSITIVE_INFINITY;

  const walls = (ring: readonly Vec2[]): void => {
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

  if (Math.abs(dir.u) >= EPS_PARALLEL) {
    for (const height of [roofHeight, baseHeight]) {
      const t = (height - origin.u) / dir.u;
      if (t < -EPS_LENGTH || t >= best) continue;
      const p: Vec2 = { e: origin.e + t * dir.e, n: origin.n + t * dir.n };
      if (pointInPolygon(prism.footprint, p)) best = Math.max(t, 0);
    }
  }

  if (!Number.isFinite(best)) return { kind: "miss" };
  return { kind: "hit", t: best };
}
