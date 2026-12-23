// CityJSON geometry primitives: vertex dereferencing, ring validation, surface
// extraction from Solid/MultiSurface boundaries + optional semantics.
//
// CityJSON rings are NOT closed in the source (the last vertex implicitly
// joins the first); every ring produced here IS closed, matching the world
// model's `Polygon` contract (`docs/DATA_MODEL.md`: rings closed, >= 4
// positions, >= 3 distinct).

import { err, ok, type Position, type Result } from "@opensun/data-model";

/** A vertex after `vertices[i] * scale + translate`. z is an ABSOLUTE elevation, not ground-relative. */
export type RealVertex = readonly [number, number, number];

export interface Transform {
  scale: readonly [number, number, number];
  translate: readonly [number, number, number];
}

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

const num3 = (v: unknown): readonly [number, number, number] | undefined => {
  if (!Array.isArray(v) || v.length !== 3) return undefined;
  const [a, b, c] = v;
  return typeof a === "number" && typeof b === "number" && typeof c === "number" ? [a, b, c] : undefined;
};

/** Reads `transform.scale`/`translate`. Absent transform => identity (caller records the assumption). */
export function readTransform(raw: unknown): Transform {
  if (!isRecord(raw)) return { scale: [1, 1, 1], translate: [0, 0, 0] };
  const scale = num3(raw["scale"]) ?? [1, 1, 1];
  const translate = num3(raw["translate"]) ?? [0, 0, 0];
  return { scale, translate };
}

/**
 * Dereferences `document.vertices` (integer grid indices) into real
 * coordinates. This is the ONLY place the quantisation transform is applied;
 * every ring index downstream refers into this array.
 */
export function resolveVertices(raw: unknown, transform: Transform): Result<RealVertex[]> {
  if (!Array.isArray(raw)) return err({ kind: "malformed-input", detail: "vertices is not an array" });
  const out: RealVertex[] = [];
  for (let i = 0; i < raw.length; i++) {
    const v = num3(raw[i]);
    if (v === undefined)
      return err({ kind: "malformed-input", detail: `vertices[${i}] is not a 3-number array` });
    const [vx, vy, vz] = v;
    const [sx, sy, sz] = transform.scale;
    const [tx, ty, tz] = transform.translate;
    const x = vx * sx + tx;
    const y = vy * sy + ty;
    const z = vz * sz + tz;
    if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(z))
      return err({ kind: "malformed-input", detail: `vertices[${i}] produced a non-finite coordinate` });
    out.push([x, y, z]);
  }
  return ok(out);
}

/** One boundary surface: outer ring first, then holes, as raw vertex indices (not yet closed). */
export interface RawSurface {
  rings: readonly (readonly number[])[];
  semanticType?: string;
}

/**
 * Flattens a Solid's shells or a MultiSurface's surfaces into a single list,
 * pairing each surface with its semantic type when `semantics` is present.
 * Solid: boundaries = Shell[] = Surface[][]; shell 0 is the outer shell, any
 * further shells are cavities. We include every shell's surfaces so height
 * extent is measured across the whole solid; footprint selection (by
 * GroundSurface semantics or lowest-z area) naturally prefers the outer shell
 * because cavities are interior and never the lowest/largest.
 */
export function extractSurfaces(
  type: "Solid" | "MultiSurface",
  boundaries: unknown,
  semantics: unknown,
): Result<RawSurface[]> {
  const semSurfaces = isRecord(semantics) && Array.isArray(semantics["surfaces"]) ? semantics["surfaces"] : undefined;
  const semTypeAt = (idx: unknown): string | undefined => {
    if (typeof idx !== "number" || semSurfaces === undefined) return undefined;
    const s = semSurfaces[idx];
    return isRecord(s) && typeof s["type"] === "string" ? s["type"] : undefined;
  };

  const surfaceFrom = (surf: unknown, semIdx: unknown, at: string): Result<RawSurface> => {
    if (!Array.isArray(surf) || surf.length === 0) return err({ kind: "malformed-input", detail: `${at}: surface has no rings` });
    const rings: number[][] = [];
    for (let i = 0; i < surf.length; i++) {
      const ring = surf[i];
      if (!Array.isArray(ring) || ring.some((n) => typeof n !== "number"))
        return err({ kind: "malformed-input", detail: `${at}[${i}]: ring is not an array of vertex indices` });
      rings.push(ring as number[]);
    }
    const semType = semTypeAt(semIdx);
    return ok(semType === undefined ? { rings } : { rings, semanticType: semType });
  };

  const out: RawSurface[] = [];
  if (type === "MultiSurface") {
    if (!Array.isArray(boundaries)) return err({ kind: "malformed-input", detail: "MultiSurface.boundaries is not an array" });
    const semValues = isRecord(semantics) && Array.isArray(semantics["values"]) ? semantics["values"] : undefined;
    for (let i = 0; i < boundaries.length; i++) {
      const s = surfaceFrom(boundaries[i], semValues?.[i], `boundaries[${i}]`);
      if (!s.ok) return s;
      out.push(s.value);
    }
    return ok(out);
  }

  // Solid
  if (!Array.isArray(boundaries)) return err({ kind: "malformed-input", detail: "Solid.boundaries is not an array" });
  const semValues = isRecord(semantics) && Array.isArray(semantics["values"]) ? semantics["values"] : undefined;
  for (let shellIdx = 0; shellIdx < boundaries.length; shellIdx++) {
    const shell = boundaries[shellIdx];
    if (!Array.isArray(shell)) return err({ kind: "malformed-input", detail: `boundaries[${shellIdx}]: shell is not an array` });
    const shellSemValues = Array.isArray(semValues?.[shellIdx]) ? (semValues[shellIdx] as unknown[]) : undefined;
    for (let i = 0; i < shell.length; i++) {
      const s = surfaceFrom(shell[i], shellSemValues?.[i], `boundaries[${shellIdx}][${i}]`);
      if (!s.ok) return s;
      out.push(s.value);
    }
  }
  return ok(out);
}

/**
 * One ring of raw vertex indices -> closed, validated real-world positions
 * (lon, lat only; z is dropped here since `Position` is 2D/3D GeoJSON and the
 * world model's footprint is planar). Closes the ring itself: CityJSON does
 * not repeat the first index at the end.
 */
export function ringPositions(indices: readonly number[], vertices: readonly RealVertex[], at: string): Result<Position[]> {
  if (indices.length < 3) return err({ kind: "malformed-input", detail: `${at}: ring has ${indices.length} vertices, need >= 3` });
  const positions: Position[] = [];
  for (const idx of indices) {
    if (!Number.isInteger(idx) || idx < 0 || idx >= vertices.length)
      return err({ kind: "malformed-input", detail: `${at}: vertex index ${idx} out of range (0..${vertices.length - 1})` });
    const v = vertices[idx] as RealVertex;
    const [lon, lat] = v;
    if (lon < -180 || lon > 180) return err({ kind: "malformed-input", detail: `${at}: vertex index ${idx} has longitude ${lon} out of range` });
    if (lat < -90 || lat > 90) return err({ kind: "malformed-input", detail: `${at}: vertex index ${idx} has latitude ${lat} out of range` });
    positions.push([lon, lat]);
  }
  const closed = [...positions, positions[0] as Position];
  const distinct = new Set(closed.slice(0, -1).map((p) => `${p[0]},${p[1]}`));
  if (distinct.size < 3) return err({ kind: "malformed-input", detail: `${at}: ring needs >= 3 distinct positions, got ${distinct.size}` });
  return ok(closed);
}

/** Shoelace area, planar approximation in lon/lat degrees — good enough to compare two rings of one object. */
export function ringArea(ring: readonly Position[]): number {
  let a = 0;
  for (let i = 0; i < ring.length - 1; i++) {
    const p = ring[i] as Position;
    const q = ring[i + 1] as Position;
    a += (p[0] as number) * (q[1] as number) - (q[0] as number) * (p[1] as number);
  }
  return Math.abs(a) / 2;
}
