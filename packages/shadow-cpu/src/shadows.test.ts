import { describe, expect, it } from "vitest";
import type { Scene } from "@opensun/data-model";
import { enuToLonLat, pointInProjectedShadow } from "@opensun/geometry";
import { lonLatToTile, type DemTile, type ElevationGrid, tileKey } from "@opensun/terrain";
import { projectedShadows } from "./shadows.js";
import type { TerrainInput } from "./scene.js";

const ORIGIN = { lon: 0, lat: 0 };
const at = (e: number, n: number) => enuToLonLat(ORIGIN, { e, n });

/** A DEM grid whose every pixel reports the same elevation, metres. */
function flatGrid(elevationMetres: number): ElevationGrid {
  const Z = 14;
  const SIZE = 8;
  const home = lonLatToTile(ORIGIN.lon, ORIGIN.lat, Z);
  const tiles = new Map<string, DemTile>();
  for (let tx = home.x - 1; tx <= home.x + 1; tx++) {
    for (let ty = home.y - 1; ty <= home.y + 1; ty++) {
      const heights = new Float32Array(SIZE * SIZE).fill(elevationMetres);
      tiles.set(tileKey(tx, ty), { width: SIZE, height: SIZE, heights });
    }
  }
  return { zoom: Z, tileSize: SIZE, tiles };
}

function rect(e0: number, e1: number, n0: number, n1: number): number[][] {
  const ring = ([[e0, n0], [e1, n0], [e1, n1], [e0, n1]] as [number, number][]).map(([e, n]) => {
    const p = at(e, n);
    return [p.lon, p.lat];
  });
  return [...ring, ring[0]!];
}

const CUBE: Scene = {
  origin: ORIGIN,
  buildings: [
    {
      id: "cube",
      footprint: { type: "Polygon", coordinates: [rect(-5, 5, -5, 5)] },
      baseHeight: 0,
      roofHeight: 10,
      heightQuality: "surveyed",
      source: { provider: "test", sourceId: "cube" },
    },
  ],
  vegetation: [],
};

const SUN_45_SOUTH = { altitudeRad: Math.PI / 4, azimuthRad: Math.PI };

describe("projectedShadows", () => {
  it("projects a 10 m cube to a 10 m shadow at 45 deg (analytic)", () => {
    const r = projectedShadows(CUBE, SUN_45_SOUTH);
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.shadows).toHaveLength(1);
    const s = r.value.shadows[0]!;
    expect(s.obstacleId).toBe("cube");
    expect(s.obstacleClass).toBe("building");
    expect(s.shadow.kind).toBe("shadow");

    // Ground plane: the footprint itself (n <= 5) plus 10 m northward, so the
    // shadow covers n in [-5, 15] and stops there.
    expect(pointInProjectedShadow(s.shadow, { e: 0, n: 14 })).toBe(true);
    expect(pointInProjectedShadow(s.shadow, { e: 0, n: 16 })).toBe(false);
    expect(pointInProjectedShadow(s.shadow, { e: 0, n: 0 })).toBe(true);
    // Nothing east or west of the 10 m wide footprint.
    expect(pointInProjectedShadow(s.shadow, { e: 6, n: 10 })).toBe(false);
  });

  it("puts the shadow tip at exactly 15 m north", () => {
    const r = projectedShadows(CUBE, SUN_45_SOUTH);
    if (!r.ok) throw new Error(r.failure.detail);
    const shadow = r.value.shadows[0]!.shadow;
    let inside = 14;
    let outside = 16;
    for (let i = 0; i < 60; i++) {
      const mid = (inside + outside) / 2;
      if (pointInProjectedShadow(shadow, { e: 0, n: mid })) inside = mid;
      else outside = mid;
    }
    expect((inside + outside) / 2).toBeCloseTo(15, 6);
  });

  it("doubles the shadow length at 26.565 deg (tan = 0.5)", () => {
    const r = projectedShadows(CUBE, { altitudeRad: Math.atan(0.5), azimuthRad: Math.PI });
    if (!r.ok) throw new Error(r.failure.detail);
    const shadow = r.value.shadows[0]!.shadow;
    expect(pointInProjectedShadow(shadow, { e: 0, n: 24.9 })).toBe(true);
    expect(pointInProjectedShadow(shadow, { e: 0, n: 25.1 })).toBe(false);
  });

  it("emits no shadow when the sun is below the horizon", () => {
    const r = projectedShadows(CUBE, { altitudeRad: -0.1, azimuthRad: Math.PI });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.shadows[0]!.shadow).toEqual({
      kind: "none",
      reason: "sun-at-or-below-min-altitude",
    });
  });

  it("keeps vegetation transmission with its shadow and is order-independent", () => {
    const veg = {
      id: "tree",
      geometry: { type: "Polygon" as const, coordinates: [rect(20, 30, 20, 30)] },
      baseHeight: 2,
      topHeight: 8,
      transmission: { direct: 0.2 },
      source: { provider: "test", sourceId: "tree" },
    };
    const scene: Scene = { ...CUBE, vegetation: [veg] };
    const a = projectedShadows(scene, SUN_45_SOUTH);
    const b = projectedShadows({ ...scene, buildings: [...scene.buildings] }, SUN_45_SOUTH);
    if (!a.ok || !b.ok) throw new Error("unexpected failure");
    expect(JSON.stringify(b.value)).toBe(JSON.stringify(a.value));
    expect(a.value.shadows.map((s) => s.obstacleId)).toEqual(["cube", "tree"]);
    expect(a.value.shadows[1]!.transmission).toBeCloseTo(0.2, 12);
  });

  it("reports one shadow per polygon of a MultiPolygon, sharing the id", () => {
    const scene: Scene = {
      ...CUBE,
      buildings: [
        {
          ...CUBE.buildings[0]!,
          footprint: {
            type: "MultiPolygon",
            coordinates: [[rect(-5, 5, -5, 5)], [rect(20, 30, -5, 5)]],
          },
        },
      ],
    };
    const r = projectedShadows(scene, SUN_45_SOUTH);
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.shadows.map((s) => s.obstacleId)).toEqual(["cube", "cube"]);
  });

  it("casts the SAME shadow geometry with a DEM at 519 m as with no DEM at 0 m (Defect 2)", () => {
    // Regression for the ~287 m displacement bug: the default plane must track
    // the ground datum a DEM places obstacles on, not stay pinned at 0.
    const terrain: TerrainInput = { grid: flatGrid(519) };
    const flat = projectedShadows(CUBE, SUN_45_SOUTH);
    const onDem = projectedShadows(CUBE, SUN_45_SOUTH, { terrain });
    if (!flat.ok || !onDem.ok) throw new Error("unexpected failure");
    // The plane itself sits at the ground datum (0 vs 519 m)...
    expect(flat.value.planeHeight).toBeCloseTo(0, 9);
    expect(onDem.value.planeHeight).toBeCloseTo(519, 9);
    // ...but the projected shadow geometry (in the plane's own 2D coordinates)
    // is identical to float precision: same footprint, same offsets.
    expect(onDem.value.shadows).toEqual(flat.value.shadows);
  });

  it("an explicit planeHeight still overrides the DEM-derived default", () => {
    const terrain: TerrainInput = { grid: flatGrid(519) };
    const r = projectedShadows(CUBE, SUN_45_SOUTH, { terrain, planeHeight: 0 });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(r.value.planeHeight).toBe(0);
    // Building base/roof are ground(519) + 0/10 = 519/529, so forcing the plane
    // to 0 (instead of the 519 m default) throws the shadow ~519-529 m north —
    // proof the explicit value was actually used, not silently replaced.
    const s = r.value.shadows[0]!;
    expect(pointInProjectedShadow(s.shadow, { e: 0, n: 524 })).toBe(true);
    expect(pointInProjectedShadow(s.shadow, { e: 0, n: 15 })).toBe(false);
  });

  it("states the flat-plane-on-slope limitation whenever a DEM is supplied", () => {
    const terrain: TerrainInput = { grid: flatGrid(519) };
    const r = projectedShadows(CUBE, SUN_45_SOUTH, { terrain });
    if (!r.ok) throw new Error(r.failure.detail);
    expect(
      r.value.limitations.some(
        (f) => f.kind === "data-limitation" && f.detail.includes("flat plane"),
      ),
    ).toBe(true);
  });

  it("names the plane as the scene-origin ground datum only when planeHeight is the default (Defect C7)", () => {
    const terrain: TerrainInput = { grid: flatGrid(519) };
    const defaulted = projectedShadows(CUBE, SUN_45_SOUTH, { terrain });
    const explicit = projectedShadows(CUBE, SUN_45_SOUTH, { terrain, planeHeight: 0 });
    if (!defaulted.ok || !explicit.ok) throw new Error("unexpected failure");
    const flatPlaneDetail = (r: typeof defaulted) =>
      r.value.limitations.find((f) => f.kind === "data-limitation" && f.detail.includes("flat plane"))
        ?.detail;
    expect(flatPlaneDetail(defaulted)).toContain("ground elevation at the scene origin");
    expect(flatPlaneDetail(explicit)).not.toContain("ground elevation at the scene origin");
  });
});
