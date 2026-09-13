/**
 * @opensun/shadow-cpu — the authoritative CPU shadow engine.
 *
 * Point sun visibility, instantaneous projected shadows and temporal exposure.
 * Pure TypeScript: terrain and obstacles are inputs, nothing is fetched, no DOM
 * and no clock. Every result that depends on a sampling choice carries it.
 */
export type { Observer, ObstacleClass, TerrainInput } from "./scene.js";
export type { Occlusion, PointVisibility, SunAngles, When } from "./visibility.js";
export { pointSunVisibility } from "./visibility.js";
export type { ObstacleShadow, SceneShadows } from "./shadows.js";
export { projectedShadows } from "./shadows.js";
export type { Exposure, ExposureRequest, Interval } from "./exposure.js";
export { pointExposure } from "./exposure.js";
