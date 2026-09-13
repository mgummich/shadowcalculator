import { EPS_AREA, EPS_LENGTH } from "./epsilon.js";
import type { Aabb, PolygonWithHoles, Ring, Vec2 } from "./types.js";

/** Where a point lies relative to a closed ring. */
export type PointRingLocation = "inside" | "outside" | "boundary";

/**
 * Shoelace signed area, square metres. Positive = counter-clockwise in ENU
 * (east-right, north-up). Vertices are summed in index order, so the result is
 * reproducible bit-for-bit for a given ring.
 */
export function signedArea(ring: Ring): number {
  let sum = 0;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const a = ring[j]!;
    const b = ring[i]!;
    sum += a.e * b.n - b.e * a.n;
  }
  return sum / 2;
}

/** Ring winding. Rings with |area| below EPS_AREA are "degenerate". */
export function ringOrientation(ring: Ring): "ccw" | "cw" | "degenerate" {
  const area = signedArea(ring);
  if (Math.abs(area) < EPS_AREA) return "degenerate";
  return area > 0 ? "ccw" : "cw";
}

/** True if `p` is within EPS_LENGTH of segment a-b (a degenerate segment is a point). */
export function pointOnSegment(a: Vec2, b: Vec2, p: Vec2): boolean {
  const de = b.e - a.e;
  const dn = b.n - a.n;
  const len2 = de * de + dn * dn;
  if (len2 < EPS_LENGTH * EPS_LENGTH) {
    const pe = p.e - a.e;
    const pn = p.n - a.n;
    return pe * pe + pn * pn < EPS_LENGTH * EPS_LENGTH;
  }
  const cross = de * (p.n - a.n) - dn * (p.e - a.e);
  // Perpendicular distance is |cross| / len; compare squared to avoid a sqrt.
  if (cross * cross > EPS_LENGTH * EPS_LENGTH * len2) return false;
  const dot = (p.e - a.e) * de + (p.n - a.n) * dn;
  const slack = EPS_LENGTH * Math.sqrt(len2);
  return dot >= -slack && dot <= len2 + slack;
}

/**
 * Crossing-number point-in-ring, with an explicit boundary band of EPS_LENGTH.
 * Orientation-agnostic.
 */
export function locatePointInRing(ring: Ring, p: Vec2): PointRingLocation {
  let inside = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const a = ring[j]!;
    const b = ring[i]!;
    if (pointOnSegment(a, b, p)) return "boundary";
    if (b.n > p.n !== a.n > p.n) {
      const eAt = ((a.e - b.e) * (p.n - b.n)) / (a.n - b.n) + b.e;
      if (p.e < eAt) inside = !inside;
    }
  }
  return inside ? "inside" : "outside";
}

/**
 * Point-in-polygon with holes. The polygon boundary — outer ring or hole ring —
 * counts as inside, so adjacent polygons sharing an edge both claim it. A point
 * strictly inside a hole is outside.
 */
export function pointInPolygon(poly: PolygonWithHoles, p: Vec2): boolean {
  const outer = locatePointInRing(poly.outer, p);
  if (outer === "boundary") return true;
  if (outer === "outside") return false;
  for (const hole of poly.holes) {
    const loc = locatePointInRing(hole, p);
    if (loc === "boundary") return true;
    if (loc === "inside") return false;
  }
  return true;
}

/** AABB of a ring, or undefined for an empty ring. */
export function aabbOfRing(ring: Ring): Aabb | undefined {
  const first = ring[0];
  if (first === undefined) return undefined;
  let minE = first.e;
  let maxE = first.e;
  let minN = first.n;
  let maxN = first.n;
  for (let i = 1; i < ring.length; i++) {
    const v = ring[i]!;
    if (v.e < minE) minE = v.e;
    if (v.e > maxE) maxE = v.e;
    if (v.n < minN) minN = v.n;
    if (v.n > maxN) maxN = v.n;
  }
  return { minE, minN, maxE, maxN };
}
