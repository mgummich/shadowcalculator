/**
 * Shared construction helpers for the Phase 2 data-quality fixtures
 * (DQ-01..DQ-12). Mirrors the style of `packages/analysis/src/conflate.test.ts`
 * and `validation/reference-scenes/helpers.ts`: build small, realistic inputs
 * by hand, no network, no snapshots.
 */
import type { BuildingCandidate, DataQualityResult, HeightMethod, HeightResult } from "@opensun/data-model";
import { HEIGHT_METHOD_LEVEL } from "@opensun/data-model";

export const ORIGIN = { lon: 11.576, lat: 48.137 };
const M_PER_DEG_LAT = 111_320;
const M_PER_DEG_LON = M_PER_DEG_LAT * Math.cos((ORIGIN.lat * Math.PI) / 180);

/** Axis-aligned rectangle in metres relative to ORIGIN, as a closed GeoJSON ring. */
export function rect(e0: number, n0: number, e1: number, n1: number) {
  const lon = (e: number) => ORIGIN.lon + e / M_PER_DEG_LON;
  const lat = (n: number) => ORIGIN.lat + n / M_PER_DEG_LAT;
  return {
    type: "Polygon" as const,
    coordinates: [
      [
        [lon(e0), lat(n0)],
        [lon(e1), lat(n0)],
        [lon(e1), lat(n1)],
        [lon(e0), lat(n1)],
        [lon(e0), lat(n0)],
      ],
    ],
  };
}

export const quality = (
  level: DataQualityResult["level"],
  provider: string,
  sourceId: string,
): DataQualityResult => ({
  level,
  issues: [],
  sources: [{ provider, sourceId }],
  assumptions: [],
});

export const height = (
  value: number,
  method: HeightMethod,
  provider: string,
  sourceId: string,
): HeightResult => ({
  value,
  method,
  quality: quality(HEIGHT_METHOD_LEVEL[method], provider, sourceId),
});

export function candidate(
  provider: string,
  sourceId: string,
  footprint: ReturnType<typeof rect>,
  opts: Partial<BuildingCandidate> = {},
): BuildingCandidate {
  return {
    candidateId: `${provider}:${sourceId}`,
    footprint,
    footprintQuality: quality("explicit", provider, sourceId),
    baseHeight: 0,
    source: { provider, sourceId },
    ...opts,
  };
}

// --- Overpass JSON builders, for fixtures that exercise the OSM parser ------

export const node = (id: number, lon: number, lat: number, tags?: Record<string, string>) => ({
  type: "node",
  id,
  lon,
  lat,
  ...(tags === undefined ? {} : { tags }),
});

export const way = (id: number, nodes: number[], tags: Record<string, string>) => ({
  type: "way",
  id,
  nodes,
  tags,
});

/** A unit square (0,0)-(0.001,0.001) way, for building fixtures. */
export function squareWay(id: number, tags: Record<string, string>) {
  const nodeIds = [id * 10 + 1, id * 10 + 2, id * 10 + 3, id * 10 + 4];
  const nodes = [
    node(nodeIds[0]!, 0, 0),
    node(nodeIds[1]!, 0.001, 0),
    node(nodeIds[2]!, 0.001, 0.001),
    node(nodeIds[3]!, 0, 0.001),
  ];
  return { nodes, way: way(id, [...nodeIds, nodeIds[0]!], tags) };
}

export function overpassBody(elements: readonly unknown[]): string {
  return JSON.stringify({ elements });
}
