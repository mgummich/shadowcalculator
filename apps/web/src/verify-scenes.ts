/**
 * Bundled synthetic scenes for `?scene=<id>`, for reproducible screenshots.
 *
 * No network, no system clock: every scene is built in memory and the sun is
 * driven only by the required `t` URL param, never by `Date.now()`. Each scene
 * is a `LoadedScene` shaped exactly like `loadScene`'s output so the rest of
 * the app (buildings layer, shadow layer, point analysis) runs unmodified
 * against it.
 */
import type {
  BuildingObstacle,
  DataQualityResult,
  HeightQuality,
  Scene,
  TerrainRef,
  VegetationObstacle,
} from "@opensun/data-model";
import { dataQuality } from "@opensun/data-model";
import { NO_CONFLATION, type LoadedScene, type SourceInfo } from "@opensun/analysis";
import type { TerrainInput } from "@opensun/analysis";
import { lonLatToTile, tilePixelToLonLat, type ElevationGrid, type DemTile } from "@opensun/terrain";

const ORIGIN = { lon: 11.5756, lat: 48.1372 }; // Munich, matches the e2e reference scenes

function building(
  id: string,
  heightQuality: HeightQuality,
  centerOffsetM: { e: number; n: number },
  halfSizeM: number,
  roofHeight: number,
): BuildingObstacle {
  // Crude local metres->degrees box around ORIGIN; fine at this scale (tens of metres).
  const mPerDegLat = 111_320;
  const mPerDegLon = mPerDegLat * Math.cos((ORIGIN.lat * Math.PI) / 180);
  const cLon = ORIGIN.lon + centerOffsetM.e / mPerDegLon;
  const cLat = ORIGIN.lat + centerOffsetM.n / mPerDegLat;
  const dLon = halfSizeM / mPerDegLon;
  const dLat = halfSizeM / mPerDegLat;
  const ring = [
    [cLon - dLon, cLat - dLat],
    [cLon + dLon, cLat - dLat],
    [cLon + dLon, cLat + dLat],
    [cLon - dLon, cLat + dLat],
    [cLon - dLon, cLat - dLat],
  ];
  return {
    id,
    footprint: { type: "Polygon", coordinates: [ring] },
    baseHeight: 0,
    roofHeight,
    heightQuality,
    source: { provider: "synthetic-verify-scene", sourceId: id },
  };
}

const ABSENT = (kind: SourceInfo["kind"], label: string): SourceInfo => ({
  kind,
  label,
  url: "n/a — synthetic verify scene",
  licence: "n/a",
  status: "absent",
  detail: "bundled synthetic scene: no provider was queried",
});

function emptyScene(): Scene {
  return { origin: ORIGIN, buildings: [], vegetation: [] };
}

function heightQualityCounts(buildings: readonly BuildingObstacle[]): Record<HeightQuality, number> {
  const counts: Record<HeightQuality, number> = {
    surveyed: 0,
    explicit: 0,
    derived: 0,
    levels: 0,
    inferred: 0,
    default: 0,
  };
  for (const b of buildings) counts[b.heightQuality]++;
  return counts;
}

function loadedFrom(
  scene: Scene,
  terrain?: TerrainInput,
  terrainSource?: SourceInfo,
  terrainRef?: TerrainRef,
  terrainQuality?: DataQualityResult,
): LoadedScene {
  let conflictCount = 0;
  for (const b of scene.buildings) conflictCount += b.conflicts?.length ?? 0;
  return {
    scene,
    ...(terrain === undefined ? {} : { terrain }),
    buildingCount: scene.buildings.length,
    vegetationCount: scene.vegetation.length,
    heightQuality: heightQualityCounts(scene.buildings),
    metrics: NO_CONFLATION,
    conflictCount,
    rejectedByProvider: {},
    ...(terrainRef === undefined ? {} : { terrainRef }),
    ...(terrainQuality === undefined ? {} : { terrainQuality }),
    sources: [
      ABSENT("buildings", "Synthetic verify scene (no OSM query)"),
      terrainSource ?? ABSENT("terrain", "Synthetic verify scene (no DEM query)"),
    ],
    failures: [],
    timingsMs: { buildings: 0, terrain: 0, total: 0 },
  };
}

/**
 * A 3x3 block of DEM tiles centred on the origin's own tile, whose pixel heights
 * come from `elevationAt(lon, lat)`. A single tile is not enough: the origin can
 * fall anywhere within its tile (arbitrarily close to an edge), and the terrain
 * horizon march samples outward for kilometres — a one-tile buffer on every side
 * keeps the march inside covered ground regardless of where the origin lands.
 */
function syntheticElevationGrid(
  zoom: number,
  tileSize: number,
  elevationAt: (lon: number, lat: number) => number,
): ElevationGrid {
  const centre = lonLatToTile(ORIGIN.lon, ORIGIN.lat, zoom);
  const tiles = new Map<string, DemTile>();
  for (let dx = -1; dx <= 1; dx++) {
    for (let dy = -1; dy <= 1; dy++) {
      const tile = { z: zoom, x: centre.x + dx, y: centre.y + dy };
      const heights = new Float32Array(tileSize * tileSize);
      for (let py = 0; py < tileSize; py++) {
        for (let px = 0; px < tileSize; px++) {
          const { lon, lat } = tilePixelToLonLat(tile, px, py, tileSize);
          heights[py * tileSize + px] = elevationAt(lon, lat);
        }
      }
      tiles.set(`${tile.x}/${tile.y}`, { width: tileSize, height: tileSize, heights });
    }
  }
  return { zoom, tileSize, tiles };
}

export type VerifyScene = {
  readonly loaded: LoadedScene;
  /** Auto-placed observation point so the analysis panel is populated without interaction. */
  readonly observationPoint: { readonly lon: number; readonly lat: number };
  readonly description: string;
};

const RIDGE_HEIGHT_M = 500;

function buildScenes(): Record<string, VerifyScene> {
  const solar: VerifyScene = {
    loaded: loadedFrom(emptyScene()),
    observationPoint: ORIGIN,
    description: "No obstacles: sun position readout only.",
  };

  const buildingsScene: Scene = {
    origin: ORIGIN,
    buildings: [
      building("b-surveyed", "surveyed", { e: -40, n: 20 }, 10, 18),
      building("b-explicit", "explicit", { e: -10, n: 20 }, 8, 12),
      building("b-levels", "levels", { e: 20, n: 20 }, 8, 15),
      building("b-inferred", "inferred", { e: 40, n: -10 }, 9, 9),
      building("b-default", "default", { e: 0, n: -30 }, 7, 6),
    ],
    vegetation: [],
  };
  const buildingsVerify: VerifyScene = {
    loaded: loadedFrom(buildingsScene),
    observationPoint: ORIGIN,
    description: "Five synthetic buildings with mixed heightQuality: surveyed, explicit, levels, inferred, default.",
  };

  // A 500 m ridge ~800 m west of the origin; a low sun near sunset (azimuth ~270 deg,
  // from the west) is blocked by it.
  const mPerDegLonAtOrigin = 111_320 * Math.cos((ORIGIN.lat * Math.PI) / 180);
  const terrainGrid = syntheticElevationGrid(11, 64, (lon, _lat) =>
    lon < ORIGIN.lon - 800 / mPerDegLonAtOrigin ? RIDGE_HEIGHT_M : 0,
  );
  // Keep the terrain horizon march inside this synthetic tile's coverage (~a few km).
  const terrainInput: TerrainInput = { grid: terrainGrid, stepMetres: 100, maxDistanceMetres: 3000 };
  const terrainVerify: VerifyScene = {
    loaded: loadedFrom(emptyScene(), terrainInput, {
      kind: "terrain",
      label: "Synthetic ridge DEM",
      url: "n/a — synthetic verify scene",
      licence: "n/a",
      status: "loaded",
      detail: `${RIDGE_HEIGHT_M} m ridge ~800 m west of the origin`,
    }),
    observationPoint: ORIGIN,
    description:
      "A synthetic 500 m ridge west of the origin, tall enough to block a low sun near sunset (azimuth ~270deg).",
  };

  // A single 10 m cube. The sun is the real (timestamp-derived) sun, same as every other
  // scene — see e2e/verify-scenes.spec.ts's `SHADOWS_T`, a pinned instant where the real
  // sun for this origin sits close to 45deg altitude due south, so the shadow is close to
  // 10 m long (offset = height / tan(altitude)).
  const cubeScene: Scene = { origin: ORIGIN, buildings: [building("cube-10m", "explicit", { e: 0, n: 0 }, 5, 10)], vegetation: [] };
  const shadowsVerify: VerifyScene = {
    loaded: loadedFrom(cubeScene),
    observationPoint: { lon: ORIGIN.lon, lat: ORIGIN.lat - 20 / 111_320 },
    description: "A single 10 m cube; at the pinned `t` the sun sits close to 45deg altitude due south.",
  };

  // A single building to the west of the point, so morning sun (low, from the east) is
  // clear and the sun swings behind the building (blocked) for a known part of the day.
  const exposureScene: Scene = {
    origin: ORIGIN,
    buildings: [building("blocker", "explicit", { e: -15, n: 0 }, 8, 20)],
    vegetation: [],
  };
  const exposureVerify: VerifyScene = {
    loaded: loadedFrom(exposureScene),
    observationPoint: ORIGIN,
    description: "A point with an obstacle to its west: a known sunny-then-shaded daily pattern.",
  };

  // Phase 2 quality/provenance fixture: one building per DataQualityLevel bucket the
  // overlay must distinguish, plus a provider conflict, a DSM terrain (triggers the
  // double-counting warning) and one vegetation obstacle. Deterministic, no network —
  // e2e/quality.spec.ts drives its assertions off this exact scene.
  const authoritative: BuildingObstacle = {
    ...building("q-authoritative", "surveyed", { e: -30, n: 15 }, 8, 22),
    source: { provider: "cityjson", sourceId: "q-authoritative" },
    heightMethod: "authoritative-lod",
    quality: {
      footprint: dataQuality("authoritative", { provider: "cityjson", dataset: "Munich LoD2" }),
      height: dataQuality(
        "authoritative",
        { provider: "cityjson", dataset: "Munich LoD2" },
        [],
        ["height taken directly from the surveyed LoD2 solid"],
      ),
      roof: dataQuality("authoritative", { provider: "cityjson", dataset: "Munich LoD2" }),
    },
    roof: {
      shape: "hipped",
      // Above the modelled top (22 m): a pitched roof whose ridge the flat-prism
      // engine does not cast, so the inspector must say so rather than let the
      // ridge read as if it were in the shadow geometry.
      ridgeHeight: 24,
      quality: dataQuality("authoritative", { provider: "cityjson", dataset: "Munich LoD2" }),
    },
    mergedFrom: [{ provider: "cityjson", sourceId: "q-authoritative" }],
  };

  const derived: BuildingObstacle = {
    ...building("q-derived", "levels", { e: 0, n: 15 }, 7, 12),
    source: { provider: "osm", sourceId: "q-derived" },
    heightMethod: "levels",
    quality: {
      footprint: dataQuality("explicit", { provider: "osm" }),
      height: dataQuality(
        "derived",
        { provider: "osm" },
        [],
        ["4 storeys x 3.0 m per storey assumed (building:levels=4, no explicit height tag)"],
      ),
    },
    mergedFrom: [{ provider: "osm", sourceId: "q-derived" }],
  };

  const conflictSelected = { provider: "osm", sourceId: "q-conflict" };
  const conflictAlternative = { provider: "overture", sourceId: "q-conflict" };
  const conflict: BuildingObstacle = {
    ...building("q-conflict", "explicit", { e: 30, n: 15 }, 7, 14),
    source: conflictSelected,
    heightMethod: "explicit-tag",
    quality: {
      footprint: dataQuality("explicit", { provider: "osm" }),
      height: {
        level: "explicit",
        issues: ["provider-conflict"],
        sources: [conflictSelected, conflictAlternative],
        assumptions: ["kept OSM's explicit height tag over Overture's conflicting explicit height"],
      },
    },
    conflicts: [
      {
        field: "height",
        reason:
          "providers disagree at the same method rank (explicit-tag); resolved by provider trust order then candidate id, value NOT averaged",
        selected: conflictSelected,
        alternatives: [{ source: conflictAlternative, value: "18 m (explicit-tag)" }],
      },
    ],
    mergedFrom: [conflictSelected, conflictAlternative],
  };

  const defaulted: BuildingObstacle = {
    ...building("q-default", "default", { e: -15, n: -20 }, 6, 8),
    source: { provider: "osm", sourceId: "q-default" },
    heightMethod: "fallback-constant",
    quality: {
      footprint: dataQuality("explicit", { provider: "osm" }),
      height: dataQuality(
        "default",
        { provider: "osm" },
        ["missing-height", "default-height"],
        ["no provider stated a height; blanket 8 m default applied during selection"],
      ),
    },
    mergedFrom: [{ provider: "osm", sourceId: "q-default" }],
  };

  const geometryDerived: BuildingObstacle = {
    ...building("q-geometry", "derived", { e: 15, n: -20 }, 6, 14),
    source: { provider: "cityjson", sourceId: "q-geometry" },
    heightMethod: "geometry-derived",
    quality: {
      footprint: dataQuality("derived", { provider: "cityjson" }),
      height: dataQuality(
        "derived",
        { provider: "cityjson" },
        [],
        ["extent of the source's own LoD 1 geometry (maxZ - minZ), not a stated height"],
      ),
    },
    mergedFrom: [{ provider: "cityjson", sourceId: "q-geometry" }],
  };

  const qualityVegetation: VegetationObstacle = {
    id: "q-veg-1",
    geometry: { type: "Point", coordinates: [ORIGIN.lon + 0.0006, ORIGIN.lat - 0.0003] },
    baseHeight: 0,
    topHeight: 9,
    transmission: { direct: 0.15 },
    source: { provider: "osm", sourceId: "q-veg-1" },
    kind: "tree",
    leafType: "broadleaved",
    quality: {
      geometry: dataQuality("explicit", { provider: "osm" }),
      height: dataQuality("inferred", { provider: "osm" }, [], ["height inferred from OSM tree species typical height"]),
      transmission: dataQuality(
        "inferred",
        { provider: "osm" },
        ["approximate-transmission"],
        ["broadleaved canopy in leaf approximated at 15% direct-beam transmission"],
      ),
    },
  };

  const qualityScene: Scene = {
    origin: ORIGIN,
    buildings: [authoritative, derived, conflict, defaulted, geometryDerived],
    vegetation: [qualityVegetation],
    terrain: {
      provider: "synthetic-dsm",
      datasetId: "synthetic-dsm-30m",
      resolutionMetres: 30,
      model: "DSM",
      verticalDatum: "EGM96",
      version: "v2026",
    },
  };
  const qualityVerify: VerifyScene = {
    loaded: loadedFrom(
      qualityScene,
      undefined,
      {
        kind: "terrain",
        label: "Synthetic DSM (quality fixture)",
        url: "n/a — synthetic verify scene",
        licence: "n/a",
        status: "loaded",
        detail: "30 m resolution, no horizon march configured",
      },
      qualityScene.terrain,
      {
        level: "derived",
        issues: ["coarse-terrain"],
        sources: [{ provider: "synthetic-dsm" }],
        assumptions: [
          "DSM includes surface objects (vegetation/buildings); using it as bare ground may double-count height for obstacles already modelled separately",
        ],
      },
    ),
    observationPoint: ORIGIN,
    description:
      "Quality/provenance fixture: one building per quality level, a provider conflict, a DSM terrain and one vegetation obstacle.",
  };

  return {
    solar,
    buildings: buildingsVerify,
    terrain: terrainVerify,
    shadows: shadowsVerify,
    exposure: exposureVerify,
    quality: qualityVerify,
  };
}

let cache: Record<string, VerifyScene> | null = null;

/** Known scene ids for `?scene=`, built once (pure, no side effects, no network). */
export function verifyScene(id: string): VerifyScene | undefined {
  cache ??= buildScenes();
  return cache[id];
}

export const VERIFY_SCENE_IDS = ["solar", "buildings", "terrain", "shadows", "exposure", "quality"] as const;
