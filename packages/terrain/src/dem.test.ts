import { describe, expect, it } from "vitest";
import { type DemEncoding, decodeDemPixel, decodeDemTile } from "./dem.js";

/** Reference encoders, written from the published specs (inverse of the decoders). */
function encode(encoding: DemEncoding, h: number): [number, number, number] {
  if (encoding === "terrarium") {
    const v = Math.round((h + 32768) * 256);
    return [(v >> 16) & 255, (v >> 8) & 255, v & 255];
  }
  const v = Math.round((h + 10000) / 0.1);
  return [(v >> 16) & 255, (v >> 8) & 255, v & 255];
}

describe("DEM decode", () => {
  it("terrarium hits its documented minimum and maximum", () => {
    expect(decodeDemPixel("terrarium", 0, 0, 0)).toBe(-32768);
    expect(decodeDemPixel("terrarium", 255, 255, 255)).toBeCloseTo(32767.99609375, 10);
  });

  it("mapbox hits its documented minimum and maximum", () => {
    expect(decodeDemPixel("mapbox", 0, 0, 0)).toBe(-10000);
    expect(decodeDemPixel("mapbox", 255, 255, 255)).toBeCloseTo(1667721.5, 6);
  });

  it("round-trips exactly, including negative elevations", () => {
    const heights = [-400, -100.5, -1, 0, 0.5, 42, 2962, 8848.5];
    for (const encoding of ["terrarium", "mapbox"] as const) {
      for (const h of heights) {
        const [r, g, b] = encode(encoding, h);
        expect(decodeDemPixel(encoding, r, g, b)).toBeCloseTo(h, 6);
      }
    }
  });

  it("the two encodings disagree wildly, so the caller must pick one", () => {
    const [r, g, b] = encode("terrarium", 1000);
    expect(Math.abs(decodeDemPixel("mapbox", r, g, b) - 1000)).toBeGreaterThan(1000);
  });

  it("decodes a whole RGBA tile row-major and ignores alpha", () => {
    const w = 3;
    const h = 2;
    const heights = [-100, 0, 250.5, 1000, -32.25, 8848];
    const rgba = new Uint8Array(w * h * 4);
    heights.forEach((v, i) => {
      const [r, g, b] = encode("terrarium", v);
      rgba.set([r, g, b, 7], i * 4);
    });
    const res = decodeDemTile("terrarium", rgba, w, h);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.value.width).toBe(3);
    expect([...res.value.heights]).toEqual(heights);
  });

  it("rejects a byte array that does not match the stated size", () => {
    const res = decodeDemTile("mapbox", new Uint8Array(10), 2, 2);
    expect(res.ok).toBe(false);
    if (res.ok) return;
    expect(res.failure.kind).toBe("malformed-input");
  });

  it("rejects a non-integer or empty size", () => {
    expect(decodeDemTile("mapbox", new Uint8Array(0), 0, 0).ok).toBe(false);
    expect(decodeDemTile("mapbox", new Uint8Array(16), 1.5, 2).ok).toBe(false);
  });
});
