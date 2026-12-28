export type SunPosition = {
  azimuthRad: number;
  altitudeRad: number;
  azimuthDeg: number;
  altitudeDeg: number;
};

export type AppState = {
  timestampUtc: string;
  center: { lat: number; lon: number };
  zoom: number;
  scene?: string | null;
};

export type FrameSample = {
  durationMs: number;
  renders: number;
  renderFps: number;
  renderFrameTimeMsMean: number;
  renderFrameTimeMsP95: number;
  idleRafCadenceFps: number;
};

export type Diagnostics = {
  ready: boolean;
  state: AppState | null;
  paramErrors: string[];
  map: {
    loaded: boolean;
    styleUrl: string | null;
    attribution: string | null;
    renderedFeatureCount: number | null;
    camera: { lat: number; lon: number; zoom: number } | null;
  };
  errors: string[];
  unhandledRejections: string[];
  frames: FrameSample | null;
  obstacleCount: number | null;
  terrainStatus: string | null;
  providerFailures: string[] | null;
  backend: "cpu" | "gpu" | "webgpu" | null;
  sun: SunPosition | null;
  queryTimingsMs: Record<string, number> | null;
  analysis: unknown;
  annualAnalysis?: unknown;
  spatialGrid?: unknown;
  shadowGeoJson: unknown;
  gridGeoJson?: unknown;
  quality: {
    selectedQuality: unknown;
    terrainModel: string | null;
    terrainResolutionMetres: number | null;
    conflictCount: number | null;
    overlayOn: boolean;
  };
  reasons: Record<string, string>;
};

export type OpenSunGlobal = {
  collect: (frameSampleMs?: number) => Promise<Diagnostics>;
  waitForPaint: () => Promise<boolean>;
};

declare global {
  interface Window {
    __opensun: OpenSunGlobal;
  }
}
