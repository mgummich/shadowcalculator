export type {
  BuildingObstacle,
  Failure,
  Geometry,
  HeightQuality,
  LeafType,
  LineString,
  MultiPolygon,
  Point,
  Polygon,
  Position,
  Result,
  Scene,
  SceneOrigin,
  Source,
  TerrainModel,
  TerrainRef,
  VegetationKind,
  VegetationObstacle,
} from "./types.js";
export { err, ok } from "./types.js";
export { parseBuildingObstacle, parsePolygonRings, parseVegetationObstacle } from "./validate.js";

export type {
  BuildingQuality,
  DataQualityIssue,
  DataQualityLevel,
  DataQualityResult,
  DataSourceRef,
  HeightMethod,
  HeightResult,
  RoofResult,
  RoofShape,
  SourceConflict,
  VegetationQuality,
} from "./quality.js";
export { HEIGHT_METHOD_LEVEL, HEIGHT_METHOD_RANK, dataQuality, isRoofShape } from "./quality.js";

export type { BuildingCandidate, CrossRef } from "./candidate.js";
