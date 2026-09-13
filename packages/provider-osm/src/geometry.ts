// Overpass element geometry assembly. Pure; no network, no tag semantics.
// Everything here either returns a real ring or an error string — never a
// fabricated or auto-repaired polygon.

import type { Position } from "@opensun/data-model";

export interface OsmNode {
  type: "node";
  id: number;
  lat: number;
  lon: number;
  tags?: Record<string, string>;
}
export interface OsmWay {
  type: "way";
  id: number;
  nodes: number[];
  tags?: Record<string, string>;
}
export interface OsmRelationMember {
  type: "node" | "way" | "relation";
  ref: number;
  role: string;
}
export interface OsmRelation {
  type: "relation";
  id: number;
  members: OsmRelationMember[];
  tags?: Record<string, string>;
}
export type OsmElement = OsmNode | OsmWay | OsmRelation;

export interface OsmIndex {
  nodes: Map<number, OsmNode>;
  ways: Map<number, OsmWay>;
  relations: Map<number, OsmRelation>;
}

export const indexElements = (elements: readonly OsmElement[]): OsmIndex => {
  const index: OsmIndex = { nodes: new Map(), ways: new Map(), relations: new Map() };
  for (const e of elements) {
    if (e.type === "node") index.nodes.set(e.id, e);
    else if (e.type === "way") index.ways.set(e.id, e);
    else index.relations.set(e.id, e);
  }
  return index;
};

/** Ok value, or a human-readable reason. Kept local: this is not a world-model Failure yet. */
type Assembled<T> = { ok: true; value: T } | { ok: false; reason: string };
const fail = <T>(reason: string): Assembled<T> => ({ ok: false, reason });

/** Node ids -> positions. Fails if any node is missing from the response. */
export function wayPositions(way: OsmWay, index: OsmIndex): Assembled<Position[]> {
  const out: Position[] = [];
  for (const ref of way.nodes) {
    const node = index.nodes.get(ref);
    if (node === undefined) return fail(`way ${way.id} references missing node ${ref}`);
    out.push([node.lon, node.lat]);
  }
  if (out.length < 2) return fail(`way ${way.id} has ${out.length} resolvable node(s)`);
  return { ok: true, value: out };
}

const same = (a: Position, b: Position): boolean => a[0] === b[0] && a[1] === b[1];

/**
 * Close an open line into a ring. Fails when it is too short to bound an area.
 * ponytail: ring self-intersection is not checked. A bowtie footprint is OSM's
 * own geometry, not something we fabricated, so it is passed through as mapped
 * and the limitation is documented rather than hidden; downstream area/winding
 * questions belong to packages/geometry. Add a segment-crossing test here if an
 * engine ever proves it needs simple rings.
 */
export function closeRing(line: readonly Position[], what: string): Assembled<Position[]> {
  const ring = [...line];
  const first = ring[0];
  const last = ring[ring.length - 1];
  if (first === undefined || last === undefined) return fail(`${what}: empty ring`);
  if (!same(first, last)) ring.push(first);
  if (ring.length < 4) return fail(`${what}: ring has ${ring.length} positions, needs >= 4`);
  return { ok: true, value: ring };
}

/**
 * Stitch multipolygon member ways into closed rings. Members may be split and
 * may run in either direction; matching is by identical endpoint coordinates.
 */
export function stitchRings(lines: readonly Position[][], what: string): Assembled<Position[][]> {
  const pending = lines.map((l) => [...l]);
  const rings: Position[][] = [];

  while (pending.length > 0) {
    const current = pending.shift() as Position[];
    for (;;) {
      const head = current[0] as Position;
      const tail = current[current.length - 1] as Position;
      if (same(head, tail)) break;
      const i = pending.findIndex(
        (l) => same(l[0] as Position, tail) || same(l[l.length - 1] as Position, tail),
      );
      if (i < 0) return fail(`${what}: ring does not close (open end at ${tail[0]},${tail[1]})`);
      const next = pending.splice(i, 1)[0] as Position[];
      if (!same(next[0] as Position, tail)) next.reverse();
      current.push(...next.slice(1));
    }
    const ring = closeRing(current, what);
    if (!ring.ok) return ring;
    rings.push(ring.value);
  }
  return { ok: true, value: rings };
}

/** Ray casting; ring must be closed. Used only to attach holes to their outer ring. */
export function pointInRing(p: Position, ring: readonly Position[]): boolean {
  const [x = 0, y = 0] = p;
  let inside = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [xi = 0, yi = 0] = ring[i] as Position;
    const [xj = 0, yj = 0] = ring[j] as Position;
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

/**
 * Group stitched outer/inner rings into GeoJSON polygons.
 * ponytail: a hole is assigned to the first outer ring containing its first
 * vertex — no nesting depth, no island-in-hole. Real OSM multipolygons with
 * nested islands are rare; revisit if one shows up.
 */
export function assemblePolygons(outers: Position[][], inners: Position[][]): Position[][][] {
  const polygons = outers.map((o) => [o]);
  for (const hole of inners) {
    const first = hole[0] as Position;
    const owner = polygons.find((p) => pointInRing(first, p[0] as Position[]));
    (owner ?? polygons[0])?.push(hole);
  }
  return polygons;
}
