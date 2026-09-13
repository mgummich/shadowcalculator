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
   * Browser vsync cadence over the same window. This is NOT app throughput: a blank
   * page reports ~60 here too. Kept only as the ceiling the render rate is judged against.
   */
  rafCadenceFps: number;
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
  sampleFrames: (durationMs: number) => Promise<FrameSample | null>;
  sun: SunPosition | null;
};

let source: Source | null = null;

export function publishDiagnostics(next: Source): void {
  source = next;
}

const NOT_YET: Record<string, string> = {
  obstacleCount: "no obstacle provider wired yet (packages/provider-osm, wave 2)",
  terrainStatus: "no terrain source wired yet (packages/terrain, wave 2)",
  providerFailures: "no data providers wired yet, so failures cannot be reported",
  backend: "no shadow engine wired yet (packages/shadow-cpu, wave 2)",
  queryTimingsMs: "no queries implemented yet (packages/analysis, wave 3)",
};

export type OpenSunGlobal = {
  collect: (frameSampleMs?: number) => Promise<Diagnostics>;
};

declare global {
  interface Window {
    __opensun: OpenSunGlobal;
  }
}

window.__opensun = {
  async collect(frameSampleMs = 1000) {
    const s = source;
    const frames = s !== null && frameSampleMs > 0 ? await s.sampleFrames(frameSampleMs) : null;
    const reasons = { ...NOT_YET };
    if (s === null) reasons["state"] = "app has not mounted";
    if (frames === null) {
      reasons["frames"] = s === null ? "app has not mounted" : "frame sampling skipped or map absent";
    }
    return {
      ready: s?.ready ?? false,
      state: s?.state ?? null,
      paramErrors: s?.paramErrors ?? [],
      map: {
        loaded: s?.mapLoaded ?? false,
        styleUrl: s?.styleUrl ?? null,
        attribution: s?.attribution() ?? null,
        renderedFeatureCount: s?.renderedFeatureCount() ?? null,
      },
      errors: [...errors],
      unhandledRejections: [...unhandledRejections],
      frames,
      obstacleCount: null,
      terrainStatus: null,
      providerFailures: null,
      backend: null,
      sun: s?.sun ?? null,
      queryTimingsMs: null,
      reasons,
    };
  },
};
