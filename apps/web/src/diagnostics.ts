/**
 * The single global the headless harness reads: `window.__opensun`.
 * Rule: a field that is not implemented yet is `null` and carries a reason in
 * `reasons`. Never put a fabricated number here.
 */

export type SunPosition = { azimuthRad: number; altitudeRad: number };

export type AppState = {
  /** UTC instant the app is rendering for. */
  timestampUtc: string;
  center: { lat: number; lon: number };
  zoom: number;
};

export type FpsSample = {
  durationMs: number;
  frames: number;
  fps: number;
  frameTimeMsMean: number;
  frameTimeMsP95: number;
};

export type Diagnostics = {
  ready: boolean;
  state: AppState;
  map: { loaded: boolean; styleUrl: string; attribution: string | null };
  errors: string[];
  unhandledRejections: string[];
  fps: FpsSample | null;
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

/** Real rAF sampling. No synthetic numbers: if no frames are painted, fps is 0. */
function measureFps(durationMs = 1000): Promise<FpsSample> {
  return new Promise((resolve) => {
    const gaps: number[] = [];
    let last = performance.now();
    const start = last;
    const tick = (now: number) => {
      gaps.push(now - last);
      last = now;
      if (now - start < durationMs) requestAnimationFrame(tick);
      else {
        const elapsed = now - start;
        const sorted = [...gaps].sort((a, b) => a - b);
        const p95 = sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * 0.95))] ?? 0;
        resolve({
          durationMs: elapsed,
          frames: gaps.length,
          fps: (gaps.length / elapsed) * 1000,
          frameTimeMsMean: gaps.length ? elapsed / gaps.length : 0,
          frameTimeMsP95: p95,
        });
      }
    };
    requestAnimationFrame(tick);
  });
}

type Source = {
  ready: boolean;
  state: AppState;
  mapLoaded: boolean;
  styleUrl: string;
  attribution: () => string | null;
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
  collect: (fpsDurationMs?: number) => Promise<Diagnostics>;
  measureFps: typeof measureFps;
};

declare global {
  interface Window {
    __opensun: OpenSunGlobal;
  }
}

window.__opensun = {
  measureFps,
  async collect(fpsDurationMs = 1000) {
    const s = source;
    const fps = fpsDurationMs > 0 ? await measureFps(fpsDurationMs) : null;
    const reasons = { ...NOT_YET };
    if (s === null) reasons["state"] = "app has not mounted";
    if (s !== null && s.sun === null) {
      reasons["sun"] = "sun position seam not connected yet (packages/solar, wave 1)";
    }
    if (fps === null) reasons["fps"] = "fps sampling disabled for this call";
    return {
      ready: s?.ready ?? false,
      state: s?.state ?? { timestampUtc: "", center: { lat: 0, lon: 0 }, zoom: 0 },
      map: {
        loaded: s?.mapLoaded ?? false,
        styleUrl: s?.styleUrl ?? "",
        attribution: s?.attribution() ?? null,
      },
      errors: [...errors],
      unhandledRejections: [...unhandledRejections],
      fps,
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
