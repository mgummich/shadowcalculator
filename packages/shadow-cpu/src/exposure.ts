/**
 * Temporal direct-sun exposure at a point.
 *
 * Sampling convention. The window is sampled at start, start + h, ... up to end
 * (h = `intervalMinutes`), and each sample REPRESENTS the half-interval on
 * either side of it — the midpoint rule. So a run of n sunny samples becomes one
 * interval of exactly n*h, the reported intervals and the daily total always
 * agree, and neither is biased early or late. A run touching the edge of the
 * window therefore extends h/2 beyond it.
 *
 * Quantisation error. A sun/shade edge is only ever located to the nearest
 * sample, so every edge carries up to h/2 of error and the daily total carries
 * up to h/2 per edge: a simple day (one sunrise-side edge, one sunset-side edge)
 * is accurate to +-h, a facade cut by five obstacles to +-2.5h. At h = 1 min that
 * is +-1 min on a simple day; at h = 10 min, +-10 min. The error does not shrink
 * with averaging — it is a systematic property of where the edges fall relative
 * to the sample grid — which is why `intervalMinutes` is part of the result and
 * must be displayed (AGENTS.md).
 *
 * Samples with the sun below the horizon are skipped, not counted as shade: the
 * distinction between night and shade is preserved everywhere in this package.
 */
import { err, ok, type Failure, type Result, type Scene } from "@opensun/data-model";
import { prepareScene, type Observer, type TerrainInput } from "./scene.js";
import { observerPosition, resolveSun, visibilityAt } from "./visibility.js";

export type Interval = { readonly start: number; readonly end: number };

export type ExposureRequest = {
  readonly observer: Observer;
  /** UTC epoch ms, inclusive. */
  readonly start: number;
  /** UTC epoch ms, inclusive. */
  readonly end: number;
  /** Sampling interval in minutes, > 0. */
  readonly intervalMinutes: number;
  /** Instant for `sunnyNow` and the "next" transitions. Defaults to `start`. */
  readonly now?: number;
  readonly terrain?: TerrainInput;
};

export type Exposure = {
  /** Evaluated exactly at `now` — not quantised. */
  readonly sunnyNow: boolean;
  /** Start of the next sunny interval after `now`, or null if there is none in range. */
  readonly nextSunTransition: number | null;
  /** End of the next sunny interval after `now`, or null if there is none in range. */
  readonly nextShadeTransition: number | null;
  /** Merged sunny runs, in time order. Their lengths sum to `directSunHours`. */
  readonly sunnyIntervals: readonly Interval[];
  readonly directSunHours: number;
  /** The sampling interval that produced every number above. Always present. */
  readonly intervalMinutes: number;
  readonly sampleCount: number;
  /** Samples skipped because the sun was below the horizon. */
  readonly belowHorizonSamples: number;
  readonly window: Interval;
  readonly limitations: readonly Failure[];
};

/** Direct-sun exposure at a point over a time window. See the module header. */
export function pointExposure(scene: Scene, request: ExposureRequest): Result<Exposure> {
  const { observer, start, end, intervalMinutes, terrain } = request;
  if (!(intervalMinutes > 0) || !Number.isFinite(intervalMinutes)) {
    return err({
      kind: "malformed-input",
      detail: `intervalMinutes must be a finite value > 0, got ${intervalMinutes}`,
    });
  }
  if (!(end >= start)) {
    return err({
      kind: "malformed-input",
      detail: `end ${end} is before start ${start}`,
    });
  }
  const prepared = prepareScene(scene, terrain);
  if (!prepared.ok) return prepared;
  const origin = observerPosition(scene, observer, terrain);
  if (!origin.ok) return origin;

  const stepMs = intervalMinutes * 60000;
  const half = stepMs / 2;
  const now = request.now ?? start;

  const sunnyIntervals: Interval[] = [];
  let sampleCount = 0;
  let belowHorizonSamples = 0;
  let sunnySamples = 0;
  let runStart: number | null = null;
  let previous = 0;

  for (let k = 0; ; k++) {
    const t = start + Math.round(k * stepMs);
    if (t > end) break;
    sampleCount++;
    const sun = resolveSun(observer, t);
    if (sun.altitudeRad <= 0) belowHorizonSamples++;
    const v = visibilityAt(prepared.value, origin.value, observer, sun, terrain);
    if (!v.ok) return v;
    if (v.value.sunny) {
      sunnySamples++;
      if (runStart === null) runStart = t - half;
      previous = t;
    } else if (runStart !== null) {
      sunnyIntervals.push({ start: runStart, end: previous + half });
      runStart = null;
    }
  }
  if (runStart !== null) sunnyIntervals.push({ start: runStart, end: previous + half });

  const nowSun = resolveSun(observer, now);
  const nowVisibility = visibilityAt(prepared.value, origin.value, observer, nowSun, terrain);
  if (!nowVisibility.ok) return nowVisibility;

  const after = (times: readonly number[]): number | null => {
    for (const t of times) if (t > now) return t;
    return null;
  };

  return ok({
    sunnyNow: nowVisibility.value.sunny,
    nextSunTransition: after(sunnyIntervals.map((i) => i.start)),
    nextShadeTransition: after(sunnyIntervals.map((i) => i.end)),
    sunnyIntervals,
    directSunHours: (sunnySamples * intervalMinutes) / 60,
    intervalMinutes,
    sampleCount,
    belowHorizonSamples,
    window: { start, end },
    limitations: prepared.value.limitations,
  });
}
