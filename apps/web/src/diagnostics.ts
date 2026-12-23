/**
 * The single global the headless harness reads: `window.__opensun`.
 * Rule: a field that is not implemented yet is `null` and carries a reason in
 * `reasons`. Never put a fabricated number, coordinate or empty string here.
 */

export type SunPosition = {
  /** Radians, 0 = North, clockwise. Authoritative. */
  azimuthRad: number;
  /** Radians above the geometric horizon. Authoritative. */
  altitudeRad: number;
  /** Degrees, for display and for readable artifacts only. */
  azimuthDeg: number;
  altitudeDeg: number;
};

export type AppState = {
  /** UTC instant the app is rendering for. */
  timestampUtc: string;
  center: { lat: number; lon: number };
  zoom: number;
};

export type FrameSample = {
  durationMs: number;
  /** MapLibre `render` events during a real camera movement — the app's own throughput. */
  renders: number;
  renderFps: number;
  renderFrameTimeMsMean: number;
  renderFrameTimeMsP95: number;
  /**
   * Browser vsync cadence, sampled in an IDLE window BEFORE the camera moves, so it is
   * a real ceiling rather than a number that sags with load. It is NOT app throughput:
   * a blank page reports the same value. Compare renderFps against it, never alone.
   */
  idleRafCadenceFps: number;
};

export type Diagnostics = {
  ready: boolean;
  state: AppState | null;
  /** URL parameters rejected at the trust boundary. Non-empty means the app is showing an error. */
  paramErrors: string[];
  map: {
    loaded: boolean;
    styleUrl: string | null;
    attribution: string | null;
    /** Features MapLibre actually has on screen. 0 means nothing was drawn. */
    renderedFeatureCount: number | null;
    /** Where the camera ACTUALLY is, read from the map — not what `state` asked for. */
    camera: { lat: number; lon: number; zoom: number } | null;
  };
  errors: string[];
  unhandledRejections: string[];
  frames: FrameSample | null;
  obstacleCount: number | null;
  terrainStatus: string | null;
  providerFailures: string[] | null;
  backend: "cpu" | "gpu" | null;
  sun: SunPosition | null;
  queryTimingsMs: Record<string, number> | null;
  /** Current point analysis result (or null if no observation point is set), for e2e assertions. */
  analysis: unknown;
  /**
   * The exact, unprocessed GeoJSON the shadow layer fed to MapLibre (null if no map or no
   * shadow source yet). Exposed here so e2e can read the raw shadow geometry through this
   * global instead of reaching into MapLibre/React internals — see e2e/harness.ts.
   */
  shadowGeoJson: unknown;
  /**
   * Quality/provenance surfaced for e2e, without reading React internals (H-UI deliverable 5).
   * `selectedQuality` is null when no building is selected in the inspector panel.
   */
  quality: {
    selectedQuality: unknown;
    terrainModel: string | null;
    terrainResolutionMetres: number | null;
    conflictCount: number | null;
    overlayOn: boolean;
  };
  reasons: Record<string, string>;
};

const errors: string[] = [];
const unhandledRejections: string[] = [];

window.addEventListener("error", (e) => {
  errors.push(e.error instanceof Error ? `${e.error.name}: ${e.error.message}` : String(e.message));
});
window.addEventListener("unhandledrejection", (e) => {
  unhandledRejections.push(String(e.reason instanceof Error ? e.reason.stack ?? e.reason.message : e.reason));
});

/**
 * Interval statistics over a series of event timestamps. Only real gaps between two
 * observed events are used — there is deliberately no synthetic "gap" from the call
 * site to the first event, which is not a frame time.
 */
export function intervalStats(times: readonly number[]): { mean: number; p95: number } {
  const gaps: number[] = [];
  for (let i = 1; i < times.length; i++) gaps.push((times[i] ?? 0) - (times[i - 1] ?? 0));
  if (gaps.length === 0) return { mean: 0, p95: 0 };
  gaps.sort((a, b) => a - b);
  const sum = gaps.reduce((a, b) => a + b, 0);
  return { mean: sum / gaps.length, p95: gaps[Math.min(gaps.length - 1, Math.floor(gaps.length * 0.95))] ?? 0 };
}

/** Browser vsync cadence only. See FrameSample.rafCadenceFps for why it is not fps. */
export function measureRafCadence(durationMs: number): Promise<number> {
  return new Promise((resolve) => {
    let ticks = 0;
    let start: number | null = null;
    const tick = (now: number) => {
      if (start === null) start = now;
      ticks++;
      if (now - start < durationMs) requestAnimationFrame(tick);
      else resolve(now - start > 0 ? (ticks / (now - start)) * 1000 : 0);
    };
    requestAnimationFrame(tick);
  });
}

type Source = {
  ready: boolean;
  state: AppState;
  paramErrors: string[];
  mapLoaded: boolean;
  styleUrl: string;
  attribution: () => string | null;
  renderedFeatureCount: () => number | null;
  camera: () => { lat: number; lon: number; zoom: number } | null;
  sampleFrames: (durationMs: number) => Promise<FrameSample | null>;
  /**
   * Resolves `true` once the map has painted a frame reflecting every style change queued so
   * far, `false` if it never went idle before the timeout. e2e calls this between a UI action
   * and its screenshot — see app.tsx `waitForPaint`.
   */
  waitForPaint: () => Promise<boolean>;
  sun: SunPosition | null;
  obstacleCount: number | null;
  terrainStatus: string | null;
  providerFailures: string[];
  queryTimingsMs: Record<string, number>;
  analysis: unknown;
  /** The raw GeoJSON handed to MapLibre's shadow source, or null. See `Diagnostics.shadowGeoJson`. */
  shadowGeoJson: () => Promise<unknown>;
  /** See `Diagnostics.quality`. */
  quality: {
    selectedQuality: unknown;
    terrainModel: string | null;
    terrainResolutionMetres: number | null;
    conflictCount: number | null;
    overlayOn: boolean;
  };
};

let source: Source | null = null;

export function publishDiagnostics(next: Source): void {
  source = next;
}

export type OpenSunGlobal = {
  collect: (frameSampleMs?: number) => Promise<Diagnostics>;
  /** See `Source.waitForPaint`. */
  waitForPaint: () => Promise<boolean>;
};

declare global {
  interface Window {
    __opensun: OpenSunGlobal;
  }
}

window.__opensun = {
  async collect(frameSampleMs = 1000) {
    const s = source;
    // Read the map block BEFORE moving the camera: sampleFrames flies away and back, and
    // the post-move tile state is neither the screenshot's view nor reproducible.
    const map = {
      loaded: s?.mapLoaded ?? false,
      styleUrl: s?.styleUrl ?? null,
      attribution: s?.attribution() ?? null,
      renderedFeatureCount: s?.renderedFeatureCount() ?? null,
      camera: s?.camera() ?? null,
    };
    const frames = s !== null && frameSampleMs > 0 ? await s.sampleFrames(frameSampleMs) : null;
    const shadowGeoJson = s !== null ? await s.shadowGeoJson() : null;
    const reasons: Record<string, string> = {};
    if (s === null) reasons["state"] = "app has not mounted";
    if (frames === null) {
      reasons["frames"] = s === null ? "app has not mounted" : "frame sampling skipped or map absent";
    }
    if ((s?.obstacleCount ?? null) === null) reasons["obstacleCount"] = "no scene loaded yet at this location";
    if ((s?.terrainStatus ?? null) === null) reasons["terrainStatus"] = "no scene loaded yet at this location";
    return {
      ready: s?.ready ?? false,
      state: s?.state ?? null,
      paramErrors: s?.paramErrors ?? [],
      map,
      errors: [...errors],
      unhandledRejections: [...unhandledRejections],
      frames,
      obstacleCount: s?.obstacleCount ?? null,
      terrainStatus: s?.terrainStatus ?? null,
      providerFailures: s?.providerFailures ?? [],
      backend: s !== null ? "cpu" : null,
      sun: s?.sun ?? null,
      queryTimingsMs: s?.queryTimingsMs ?? {},
      analysis: s?.analysis ?? null,
      shadowGeoJson,
      quality: s?.quality ?? {
        selectedQuality: null,
        terrainModel: null,
        terrainResolutionMetres: null,
        conflictCount: null,
        overlayOn: false,
      },
      reasons,
    };
  },
  waitForPaint: async () => (source === null ? false : await source.waitForPaint()),
};
