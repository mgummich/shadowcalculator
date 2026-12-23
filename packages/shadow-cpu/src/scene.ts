/**
 * Scene -> geometry prisms, in the scene's local ENU frame.
 *
 * Vertical datum. Obstacle `baseHeight`/`roofHeight` and the observer's
 * `heightAboveGround` are metres above GROUND, so a common vertical datum is
 * needed before any of them can be compared. With a DEM the ground under each
 * object is sampled from it; without a DEM there is no ground, so every height
 * is taken relative to one shared datum and that assumption is reported as a
 * `data-limitation` in the result. Ground is never invented (AGENTS.md).
 *
 * Ground under an obstacle is sampled at the first vertex of its outer ring —
 * a representative point, not an average. For a footprint spanning a slope the
 * error is the relief across the footprint; a per-vertex ground model would
 * need a sloped prism, which `@opensun/geometry` does not have.
 */
import {
  err,
  ok,
  type Failure,
  type Geometry,
  type MultiPolygon,
  type Polygon,
  type Result,
  type Scene,
} from "@opensun/data-model";
import { lonLatToEnu, type Prism, type Ring, type Vec2 } from "@opensun/geometry";
import { sampleElevation, type ElevationGrid } from "@opensun/terrain";

/** DEM plus the march parameters used for the terrain horizon. */
export type TerrainInput = {
  readonly grid: ElevationGrid;
  /** Passed straight to `marchTerrainHorizon`; its defaults apply when omitted. */
  readonly stepMetres?: number;
  readonly maxDistanceMetres?: number;
};

/** Observer position. `heightAboveGround` is metres above the ground surface. */
export type Observer = {
  readonly lon: number;
  readonly lat: number;
  readonly heightAboveGround: number;
};

export type ObstacleClass = "building" | "vegetation";

/** One scene obstacle reduced to prisms in the scene ENU frame. */
export type PreparedObstacle = {
  readonly id: string;
  readonly obstacleClass: ObstacleClass;
  /** A MultiPolygon footprint yields one prism per polygon; all share the id. */
  readonly prisms: readonly Prism[];
  /** Fraction of the direct beam that passes through, 0..1. Buildings are 0. */
  readonly transmission: number;
};

export type PreparedScene = {
  /** Sorted by id — fixed iteration order regardless of input order. */
  readonly buildings: readonly PreparedObstacle[];
  readonly vegetation: readonly PreparedObstacle[];
  readonly limitations: readonly Failure[];
  /** True when a DEM was supplied. */
  readonly hasTerrain: boolean;
};

const byId = (a: PreparedObstacle, b: PreparedObstacle): number =>
  a.id < b.id ? -1 : a.id > b.id ? 1 : 0;

/** Ground elevation in metres at a position; 0 (shared datum) without a DEM. */
export function groundElevation(
  terrain: TerrainInput | undefined,
  lon: number,
  lat: number,
): Result<number> {
  if (terrain === undefined) return ok(0);
  return sampleElevation(terrain.grid, lon, lat);
}

/** GeoJSON ring (closed, lon/lat) -> ENU ring with the repeated vertex dropped. */
function toRing(origin: { lon: number; lat: number }, positions: readonly (readonly number[])[]): Ring {
  const n = positions.length;
  const last = positions[n - 1]!;
  const first = positions[0]!;
  const closed = last[0] === first[0] && last[1] === first[1];
  const count = closed ? n - 1 : n;
  const out: Vec2[] = [];
  for (let i = 0; i < count; i++) {
    const p = positions[i]!;
    out.push(lonLatToEnu(origin, { lon: p[0] as number, lat: p[1] as number }));
  }
  return out;
}

function polygonsOf(g: Polygon | MultiPolygon): readonly (readonly (readonly number[])[])[][] {
  return g.type === "Polygon"
    ? [g.coordinates as (readonly (readonly number[])[])[]]
    : (g.coordinates as (readonly (readonly number[])[])[][]);
}

function toPrisms(
  origin: { lon: number; lat: number },
  terrain: TerrainInput | undefined,
  g: Polygon | MultiPolygon,
  baseHeight: number,
  topHeight: number,
): Result<Prism[]> {
  const prisms: Prism[] = [];
  for (const rings of polygonsOf(g)) {
    const outerPositions = rings[0];
    if (outerPositions === undefined || outerPositions.length < 4) {
      return err({ kind: "malformed-input", detail: "polygon without a valid outer ring" });
    }
    const anchor = outerPositions[0]!;
    const ground = groundElevation(terrain, anchor[0] as number, anchor[1] as number);
    if (!ground.ok) return ground;
    prisms.push({
      footprint: {
        outer: toRing(origin, outerPositions),
        holes: rings.slice(1).map((r) => toRing(origin, r)),
      },
      baseHeight: ground.value + baseHeight,
      roofHeight: ground.value + topHeight,
    });
  }
  return ok(prisms);
}

const isAreal = (g: Geometry): g is Polygon | MultiPolygon =>
  g.type === "Polygon" || g.type === "MultiPolygon";

/**
 * Reduce a scene to prisms once, so a temporal query does not redo it per sample.
 *
 * Vegetation with a Point or LineString geometry has no volume and cannot occlude
 * anything: it is skipped and reported, never given an invented canopy radius.
 * Vegetation whose `transmission.direct` is 1 is fully transparent and is dropped.
 */
export function prepareScene(scene: Scene, terrain?: TerrainInput): Result<PreparedScene> {
  const limitations: Failure[] = [];
  if (terrain === undefined) {
    limitations.push({
      kind: "data-limitation",
      detail:
        "no DEM supplied: the terrain horizon was not evaluated and all heights are " +
        "taken relative to a single shared ground datum",
    });
  } else {
    // The DEM's own caveats must travel with every answer that used it, not only sit in
    // the terrain-provenance panel: a DSM (or a mosaic whose surface is unclassified)
    // already contains buildings and canopy, so sampling it as bare ground double-counts
    // the obstacles modelled separately.
    //
    // The wording lives once, in `@opensun/terrain`'s `buildDemQuality`, and is forwarded
    // here. A scene that declares a DSM but carries no quality block (a hand-built scene
    // feeding the engine directly) still gets the caveat, from `model` alone.
    const terrainQuality = scene.terrain?.quality;
    if (terrainQuality !== undefined) {
      for (const assumption of terrainQuality.assumptions) {
        limitations.push({ kind: "data-limitation", detail: assumption });
      }
    } else if (scene.terrain?.model !== undefined && scene.terrain.model !== "DTM") {
      limitations.push({
        kind: "data-limitation",
        detail: `terrain surface model is ${scene.terrain.model}: elevations may already include buildings and canopy, so an answer derived from it can double-count obstacles modelled separately`,
      });
    }
  }
  const buildings: PreparedObstacle[] = [];
  for (const b of scene.buildings) {
    const prisms = toPrisms(scene.origin, terrain, b.footprint, b.baseHeight, b.roofHeight);
    if (!prisms.ok) return prisms;
    buildings.push({
      id: b.id,
      obstacleClass: "building",
      prisms: prisms.value,
      transmission: 0,
    });
  }
  const vegetation: PreparedObstacle[] = [];
  for (const v of scene.vegetation) {
    if (!isAreal(v.geometry)) {
      limitations.push({
        kind: "data-limitation",
        detail: `vegetation ${v.id}: ${v.geometry.type} geometry has no volume and was not modelled as an occluder`,
      });
      continue;
    }
    if (v.phenology !== undefined) {
      limitations.push({
        kind: "data-limitation",
        detail: `vegetation ${v.id}: leaf-off transmission is not modelled; transmission.direct ${v.transmission.direct} is applied all year`,
      });
    }
    if (v.transmission.direct >= 1) continue;
    const prisms = toPrisms(scene.origin, terrain, v.geometry, v.baseHeight, v.topHeight);
    if (!prisms.ok) return prisms;
    vegetation.push({
      id: v.id,
      obstacleClass: "vegetation",
      prisms: prisms.value,
      transmission: v.transmission.direct,
    });
  }
  buildings.sort(byId);
  vegetation.sort(byId);
  limitations.sort((a, b) => (a.detail < b.detail ? -1 : a.detail > b.detail ? 1 : 0));
  return ok({ buildings, vegetation, limitations, hasTerrain: terrain !== undefined });
}
