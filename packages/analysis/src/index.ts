/**
 * @opensun/analysis — the seam that composes the providers and the CPU engine
 * into the API the web app calls. It orchestrates the two independent scene
 * fetches, rolls up provenance and failures, and derives the solar-day window;
 * it never reimplements geometry, solar or visibility math (`@opensun/shadow-cpu`
 * owns that and is re-exported below unchanged). Usable headless: `fetch` and
 * image decoding are injected, nothing touches the DOM or a browser global at
 * module scope.
 */
export type { LoadedScene, SceneLoadRequest, SourceInfo } from "./scene-load.js";
export { loadScene } from "./scene-load.js";

export type { CandidateGroup, ConflateMetrics, ConflateOptions, ConflateResult } from "./conflate.js";
export { NO_CONFLATION, conflateBuildings } from "./conflate.js";

export type { PointAnalysis, PointAnalysisRequest } from "./point-analysis.js";
export { analyzePoint } from "./point-analysis.js";

export { bboxAround, solarDayWindow } from "./geo.js";

// Re-exported unchanged so the UI never imports @opensun/shadow-cpu directly.
export type {
  Exposure,
  ExposureRequest,
  Interval,
  Observer,
  Occlusion,
  ObstacleClass,
  PointVisibility,
  SunAngles,
  TerrainInput,
  When,
} from "@opensun/shadow-cpu";
