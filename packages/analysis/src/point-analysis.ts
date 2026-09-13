/**
 * `analyzePoint` — the seam that turns a `LoadedScene` plus a point/time into
 * the instantaneous visibility and the day's exposure. It calls straight into
 * `@opensun/shadow-cpu` for both and returns its types unchanged; the only
 * work done here is deriving the solar-day window, timing the two calls and
 * rolling up their `limitations` into one deduplicated `failures` list.
 */
import { err, ok, type Failure, type Result } from "@opensun/data-model";
import {
  pointExposure,
  pointSunVisibility,
  type Exposure,
  type Observer,
  type PointVisibility,
} from "@opensun/shadow-cpu";
import { now } from "./clock.js";
import { solarDayWindow } from "./geo.js";
import type { LoadedScene, SourceInfo } from "./scene-load.js";

export type PointAnalysisRequest = {
  readonly loaded: LoadedScene;
  readonly lon: number;
  readonly lat: number;
  /** Metres above ground. Default 1.6 (standing eye height) — state it in the result. */
  readonly observerHeightMetres?: number;
  /** The instant "now" means for this query, UTC epoch ms. */
  readonly timestamp: number;
  /** Default 5. */
  readonly intervalMinutes?: number;
};

export type PointAnalysis = {
  readonly visibility: PointVisibility;
  readonly exposure: Exposure;
  readonly observerHeightMetres: number;
  /** Solar-day window actually analysed, UTC epoch ms. See `solarDayWindow`. */
  readonly day: { readonly start: number; readonly end: number };
  readonly sources: readonly SourceInfo[];
  readonly failures: readonly Failure[];
  readonly timingsMs: { readonly visibility: number; readonly exposure: number };
};

const DEFAULT_OBSERVER_HEIGHT_M = 1.6;
const DEFAULT_INTERVAL_MINUTES = 5;

function dedupeFailures(a: readonly Failure[], b: readonly Failure[]): Failure[] {
  const seen = new Set<string>();
  const out: Failure[] = [];
  for (const f of [...a, ...b]) {
    const key = `${f.kind}:${f.detail}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(f);
  }
  return out;
}

export function analyzePoint(r: PointAnalysisRequest): Result<PointAnalysis> {
  const intervalMinutes = r.intervalMinutes ?? DEFAULT_INTERVAL_MINUTES;
  if (!(intervalMinutes > 0) || !Number.isFinite(intervalMinutes)) {
    return err({
      kind: "malformed-input",
      detail: `intervalMinutes must be a finite value > 0, got ${intervalMinutes}`,
    });
  }
  if (!Number.isFinite(r.lon) || r.lon < -180 || r.lon > 180) {
    return err({ kind: "malformed-input", detail: `lon out of range: ${r.lon}` });
  }
  if (!Number.isFinite(r.lat) || r.lat < -90 || r.lat > 90) {
    return err({ kind: "malformed-input", detail: `lat out of range: ${r.lat}` });
  }

  const observerHeightMetres = r.observerHeightMetres ?? DEFAULT_OBSERVER_HEIGHT_M;
  const observer: Observer = { lon: r.lon, lat: r.lat, heightAboveGround: observerHeightMetres };
  const day = solarDayWindow(r.lon, r.timestamp);
  const terrain = r.loaded.terrain;

  const tVis0 = now();
  const visibility = pointSunVisibility(r.loaded.scene, observer, r.timestamp, terrain);
  const visibilityMs = now() - tVis0;
  if (!visibility.ok) return visibility;

  const tExp0 = now();
  const exposure = pointExposure(r.loaded.scene, {
    observer,
    start: day.start,
    end: day.end,
    intervalMinutes,
    now: r.timestamp,
    ...(terrain === undefined ? {} : { terrain }),
  });
  const exposureMs = now() - tExp0;
  if (!exposure.ok) return exposure;

  return ok({
    visibility: visibility.value,
    exposure: exposure.value,
    observerHeightMetres,
    day,
    sources: r.loaded.sources,
    failures: dedupeFailures(visibility.value.limitations, exposure.value.limitations),
    timingsMs: { visibility: visibilityMs, exposure: exposureMs },
  });
}
