// OSM length-tag parsing. Metres unless a unit says otherwise (OSM wiki: units).
// Nonsense is rejected, never guessed: a wrong height is worse than a missing one.

const FEET_TO_M = 0.3048;

// OSM wiki specifies "." as the decimal separator. "1,234" is not a length:
// reading it as 1.234 m would be a 1000x error at the highest confidence label.
const NUMBER = String.raw`\d+(?:\.\d+)?`;
// 12 | 12 m | 12 metre(s)/meter(s)
const METRES = new RegExp(String.raw`^(${NUMBER})\s*(?:m|metres?|meters?)?$`, "i");
// 12 ft | 12 feet | 12' | 12'6" | 12' 6''
const FEET = new RegExp(String.raw`^(${NUMBER})\s*(?:ft|feet|')(?:\s*(${NUMBER})\s*(?:in|inches|"|''))?$`, "i");

const toNumber = (s: string): number => Number(s);

/**
 * Parse an OSM length tag to metres. Returns undefined for anything that is not
 * unambiguously a length ("about 12", "12-15", "high", "").
 */
export function parseLengthMetres(raw: string): number | undefined {
  const s = raw.trim();
  if (s.length === 0) return undefined;

  const m = METRES.exec(s);
  if (m?.[1] !== undefined) {
    const v = toNumber(m[1]);
    return Number.isFinite(v) ? v : undefined;
  }

  const f = FEET.exec(s);
  if (f?.[1] !== undefined) {
    const inches = f[2] === undefined ? 0 : toNumber(f[2]);
    const v = (toNumber(f[1]) + inches / 12) * FEET_TO_M;
    return Number.isFinite(v) ? v : undefined;
  }

  return undefined;
}
