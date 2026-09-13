import { EPS_LENGTH, EPS_SIN } from "./epsilon.js";
import { pointInPolygon } from "./polygon.js";
import type { PolygonWithHoles, Prism, Ring, Vec2, Vec3 } from "./types.js";

/**
 * Shadow of a prism on a horizontal plane.
 *
 * Representation: an unordered list of simple polygons whose UNION is the shadow
 * region. No boolean union is performed — that is the simplest representation
 * that is exactly correct for non-convex footprints and for footprints with
 * holes, and it is all an occlusion test needs (see `pointInProjectedShadow`).
 * The pieces are the projected base outline, the projected roof outline, and one
 * quad per footprint edge (outer ring and hole rings alike) sweeping between them.
 */
export type PrismShadow =
  | { readonly kind: "shadow"; readonly pieces: readonly PolygonWithHoles[] }
  | {
      readonly kind: "none";
      readonly reason: "sun-at-or-below-min-altitude" | "prism-at-or-below-plane";
    };

/**
 * Project `prism` onto the horizontal plane u = `planeHeight` for sun direction
 * `sunDir` — a unit ENU vector pointing FROM the scene TOWARDS the sun, so
 * `sunDir.u = sin(altitude)`. Below EPS_SIN the sun is at or under the effective
 * horizon and no shadow is emitted; see epsilon.ts for why that floor exists.
 *
 * Only the part of the prism above the plane casts onto it; the base outline is
 * clamped to the plane accordingly. Vertices are emitted in fixed index order.
 */
export function projectPrismShadow(
  prism: Prism,
  sunDir: Vec3,
  planeHeight: number,
): PrismShadow {
  // sunDir.u = sin(altitude) is dimensionless, and it divides every emitted
  // coordinate, so it is floored by EPS_SIN rather than by a length tolerance.
  if (sunDir.u <= EPS_SIN) {
    return { kind: "none", reason: "sun-at-or-below-min-altitude" };
  }
  if (prism.roofHeight <= planeHeight + EPS_LENGTH) {
    return { kind: "none", reason: "prism-at-or-below-plane" };
  }
  const base = Math.max(prism.baseHeight, planeHeight);

  const offsetAt = (height: number): Vec2 => {
    const k = (height - planeHeight) / sunDir.u;
    return { e: -sunDir.e * k, n: -sunDir.n * k };
  };
  const baseOffset = offsetAt(base);
  const roofOffset = offsetAt(prism.roofHeight);
  const shift = (ring: Ring, by: Vec2): Vec2[] =>
    ring.map((v) => ({ e: v.e + by.e, n: v.n + by.n }));

  const pieces: PolygonWithHoles[] = [
    {
      outer: shift(prism.footprint.outer, baseOffset),
      holes: prism.footprint.holes.map((h) => shift(h, baseOffset)),
    },
    {
      outer: shift(prism.footprint.outer, roofOffset),
      holes: prism.footprint.holes.map((h) => shift(h, roofOffset)),
    },
  ];

  const sweep = (ring: Ring): void => {
    for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
      const a = ring[j]!;
      const b = ring[i]!;
      pieces.push({
        outer: [
          { e: a.e + baseOffset.e, n: a.n + baseOffset.n },
          { e: b.e + baseOffset.e, n: b.n + baseOffset.n },
          { e: b.e + roofOffset.e, n: b.n + roofOffset.n },
          { e: a.e + roofOffset.e, n: a.n + roofOffset.n },
        ],
        holes: [],
      });
    }
  };
  sweep(prism.footprint.outer);
  for (const hole of prism.footprint.holes) sweep(hole);

  return { kind: "shadow", pieces };
}

/** True if `p` (on the shadow plane) lies in any piece of the projected shadow. */
export function pointInProjectedShadow(shadow: PrismShadow, p: Vec2): boolean {
  if (shadow.kind === "none") return false;
  for (const piece of shadow.pieces) {
    if (pointInPolygon(piece, p)) return true;
  }
  return false;
}
