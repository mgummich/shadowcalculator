/**
 * Cross-provider candidate invariants.
 *
 * `BuildingCandidate` is the contract every provider must satisfy for the
 * pipeline to be trustworthy, and nothing validated it until now: each provider
 * assembles its own candidates in typed code, so a missing height, a hand-picked
 * quality level or a duplicate id would only surface as a wrong answer later.
 * This runs all three REAL parsers and checks the invariants on their output, so
 * the contract is pinned once, against every provider, instead of per provider.
 *
 * The invariants and why each exists:
 *
 * 1. `candidateId` is unique and equals `${source.provider}:${source.sourceId}`.
 *    Conflation keys identity off this id, so a collision would merge two
 *    unrelated buildings or drop one silently.
 * 2. The footprint is a Polygon/MultiPolygon with a closed ring of >= 3 distinct
 *    positions: geometry is never repaired downstream.
 * 3. `baseHeight` is finite and `height.value` (when stated) is finite and > 0.
 * 4. `height.quality.level` is exactly `HEIGHT_METHOD_LEVEL[method]` — a provider
 *    may not hand-pick a level its method does not justify.
 * 5. No provider emits `fallback-constant`: the blanket default is applied once,
 *    during selection, never by a source of data.
 */
import { describe, expect, it } from "vitest";
import { HEIGHT_METHOD_LEVEL, type BuildingCandidate } from "@opensun/data-model";
import { parseOverpassCandidates } from "@opensun/provider-osm";
import { parseOvertureBuildings } from "@opensun/provider-overture";
import { parseCityJson } from "@opensun/provider-cityjson";
import { overpassBody, squareWay } from "./helpers.js";

/** 1 m-scale square, in degrees, for the Overture fixture. */
const squareGeom = {
  type: "Polygon",
  coordinates: [
    [
      [11.576, 48.137],
      [11.5761, 48.137],
      [11.5761, 48.1371],
      [11.576, 48.1371],
      [11.576, 48.137],
    ],
  ],
};

function assertCandidateInvariants(providerLabel: string, candidates: readonly BuildingCandidate[]): void {
  const ids = new Set<string>();
  for (const c of candidates) {
    expect(c.candidateId, `${providerLabel}: id is namespaced`).toBe(`${c.source.provider}:${c.source.sourceId}`);
    expect(ids.has(c.candidateId), `${providerLabel}: id ${c.candidateId} is unique`).toBe(false);
    ids.add(c.candidateId);

    const geometry = c.footprint as unknown as { type: string; coordinates: unknown };
    expect(geometry.type === "Polygon" || geometry.type === "MultiPolygon", `${providerLabel}: areal geometry`).toBe(true);
    // A Polygon's coordinates are [ring...]; a MultiPolygon's are [[ring...]...]. Take the
    // first polygon either way, then its first (outer) ring.
    const firstPolygon = (geometry.type === "Polygon" ? [geometry.coordinates] : (geometry.coordinates as unknown[]))[0] as unknown[];
    const outer = firstPolygon[0] as readonly (readonly number[])[];
    expect(outer, `${providerLabel}: ${c.candidateId} has an outer ring`).toBeDefined();
    expect(outer.length, `${providerLabel}: ${c.candidateId} ring is closed and >= 4 positions`).toBeGreaterThanOrEqual(4);
    expect(outer[0], `${providerLabel}: ${c.candidateId} ring closes on itself`).toEqual(outer[outer.length - 1]);
    const distinct = new Set(outer.map((p) => `${p[0]},${p[1]}`));
    expect(distinct.size, `${providerLabel}: ${c.candidateId} has >= 3 distinct positions`).toBeGreaterThanOrEqual(3);

    expect(Number.isFinite(c.baseHeight), `${providerLabel}: ${c.candidateId} baseHeight is finite`).toBe(true);
    if (c.height !== undefined) {
      expect(c.height.method, `${providerLabel}: ${c.candidateId} never uses the fallback`).not.toBe("fallback-constant");
      expect(Number.isFinite(c.height.value) && c.height.value > 0, `${providerLabel}: ${c.candidateId} height > 0`).toBe(true);
      expect(c.height.quality.level, `${providerLabel}: ${c.candidateId} level matches its method`).toBe(
        HEIGHT_METHOD_LEVEL[c.height.method],
      );
    }
  }
}

describe("BuildingCandidate invariants — every provider, via its real parser", () => {
  it("provider-osm", () => {
    const { nodes, way } = squareWay(1, { building: "yes", height: "12" });
    const parsed = parseOverpassCandidates(JSON.parse(overpassBody([...nodes, way])));
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    expect(parsed.value.candidates).toHaveLength(1);
    assertCandidateInvariants("osm", parsed.value.candidates);
  });

  it("provider-osm: a candidate with no stated height leaves `height` absent", () => {
    const { nodes, way } = squareWay(2, { building: "yes" });
    const parsed = parseOverpassCandidates(JSON.parse(overpassBody([...nodes, way])));
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    assertCandidateInvariants("osm", parsed.value.candidates);
    expect(parsed.value.candidates[0]?.height, "no provider invents a height").toBeUndefined();
  });

  it("provider-overture", () => {
    const parsed = parseOvertureBuildings([
      { id: "gers-1", geometry: squareGeom, height: 12 },
      { id: "gers-2", geometry: squareGeom, num_floors: 4 },
      { id: "gers-3", geometry: squareGeom },
    ]);
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    expect(parsed.value.candidates).toHaveLength(3);
    assertCandidateInvariants("overture", parsed.value.candidates);
    expect(parsed.value.candidates[2]?.height, "no provider invents a height").toBeUndefined();
  });

  it("provider-cityjson", () => {
    const parsed = parseCityJson({
      type: "CityJSON",
      version: "1.1",
      CityObjects: {
        "box-1": { type: "Building", geometry: [{ type: "Solid", lod: "2", boundaries: [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]] }] },
      },
      vertices: [
        [0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0],
        [0, 0, 4], [1, 0, 4], [1, 1, 4], [0, 1, 4],
      ],
      transform: { scale: [0.001, 0.001, 1], translate: [11.576, 48.137, 0] },
    });
    if (!parsed.ok) throw new Error(parsed.failure.detail);
    expect(parsed.value.candidates).toHaveLength(1);
    assertCandidateInvariants("cityjson", parsed.value.candidates);
  });
});
