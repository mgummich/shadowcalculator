import { err, ok, type Result } from "@opensun/data-model";

/**
 * DEM tile decoding from raw RGBA bytes. No canvas, no DOM: the caller decodes
 * the PNG elsewhere and hands over the pixels.
 *
 * The encoding is NEVER guessed — the two schemes produce plausible-looking but
 * wrong elevations when swapped (a Terrarium tile read as Terrain-RGB is off by
 * kilometres). The caller must know its tile source and say which one it is:
 *
 *   "terrarium"  Mapzen / AWS Terrain Tiles:  h = (R*256 + G + B/256) - 32768
 *                range -32768 .. +32767.996 m, step 1/256 m
 *   "mapbox"     Mapbox Terrain-RGB:          h = -10000 + (R*65536 + G*256 + B)*0.1
 *                range -10000 .. +1667721.5 m, step 0.1 m
 */
export type DemEncoding = "terrarium" | "mapbox";

/**
 * Decoded elevations in metres, row-major from the north-west pixel.
 *
 * Stored as Float32: exact for Terrarium's 1/256 m step and for Mapbox's 0.1 m
 * step throughout the terrestrial range (|h| < 10 km), but Mapbox's step is
 * progressively lost above ~1e6 m — a range no DEM of Earth uses. Use
 * `decodeDemPixel` when a bit-exact round-trip of an arbitrary code is needed.
 */
export type DemTile = {
  readonly width: number;
  readonly height: number;
  /** length === width * height */
  readonly heights: Float32Array;
};

/** Elevation in metres from one RGB triple. Exact inverse of the encodings above. */
export function decodeDemPixel(encoding: DemEncoding, r: number, g: number, b: number): number {
  return encoding === "terrarium"
    ? r * 256 + g + b / 256 - 32768
    : -10000 + (r * 65536 + g * 256 + b) * 0.1;
}

/**
 * Decode a `width * height` RGBA byte array (4 bytes per pixel, row-major,
 * north-west origin) into elevations in metres. RGB only; alpha is ignored.
 */
export function decodeDemTile(
  encoding: DemEncoding,
  rgba: Uint8Array,
  width: number,
  height: number,
): Result<DemTile> {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0) {
    return err({ kind: "malformed-input", detail: `bad DEM tile size ${width}x${height}` });
  }
  if (rgba.length !== width * height * 4) {
    return err({
      kind: "malformed-input",
      detail: `DEM tile byte length ${rgba.length} != ${width * height * 4} for ${width}x${height} RGBA`,
    });
  }
  const heights = new Float32Array(width * height);
  for (let i = 0; i < heights.length; i++) {
    const o = i * 4;
    heights[i] = decodeDemPixel(encoding, rgba[o] as number, rgba[o + 1] as number, rgba[o + 2] as number);
  }
  return ok({ width, height, heights });
}
