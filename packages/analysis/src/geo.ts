/** Pure geo helpers: solar-day window and bbox sizing. No fetch, no scene state. */
import { EARTH_RADIUS_M } from "@opensun/terrain";

const HOUR_MS = 3_600_000;
const DAY_MS = 24 * HOUR_MS;

/**
 * The 24 h window centred on the observer's solar noon, derived from longitude
 * as `offset = lon/15` hours exactly (15 deg per hour of Earth's rotation) —
 * not rounded to a timezone boundary or DST rule. The window is deterministic
 * and needs no timezone database; for a direct-sun question the solar day is
 * the meaningful day anyway. `timestamp` (UTC epoch ms) only picks which solar
 * day the window falls on.
 */
export function solarDayWindow(lon: number, timestamp: number): { start: number; end: number } {
  const offsetMs = (lon / 15) * HOUR_MS;
  // Shift onto a "local solar" number line where solar noon lands on the
  // half-day mark, find that day's start, then shift back to UTC.
  const localSolarTime = timestamp + offsetMs;
  const localDayStart = Math.floor(localSolarTime / DAY_MS) * DAY_MS;
  const noonUtc = localDayStart + DAY_MS / 2 - offsetMs;
  return { start: noonUtc - DAY_MS / 2, end: noonUtc + DAY_MS / 2 };
}

/**
 * bbox of the given radius (metres) around a point. Used to size a scene fetch.
 * Latitude span is clamped to [-90, 90] so a near-pole point (>~89.995 deg)
 * still produces a WGS84-valid bbox instead of `loadScene` rejecting it as
 * malformed input. Longitude is left unclamped: a bbox that crosses the
 * antimeridian (near +-180 lon) is a known ceiling, not handled here — that
 * needs a split bbox, real work with no Milestone 1 need.
 */
export function bboxAround(
  lon: number,
  lat: number,
  radiusMetres: number,
): { south: number; west: number; north: number; east: number } {
  const latSpanDeg = (radiusMetres / EARTH_RADIUS_M) * (180 / Math.PI);
  const lonSpanDeg = latSpanDeg / Math.cos((lat * Math.PI) / 180);
  return {
    south: Math.max(lat - latSpanDeg, -90),
    west: lon - lonSpanDeg,
    north: Math.min(lat + latSpanDeg, 90),
    east: lon + lonSpanDeg,
  };
}
