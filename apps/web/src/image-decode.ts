/**
 * The app's browser adapter for DEM raster decoding: `createImageBitmap` + `OffscreenCanvas`
 * are browser (and worker) globals, so this lives here and NOT in `@opensun/terrain`, whose
 * whole contract is "raw DEM bytes in, elevations out, no DOM, no canvas". The terrain
 * package takes a `decodeImage` callback precisely so this boundary stays outside it.
 */
export async function decodeImageBitmap(
  bytes: ArrayBuffer,
): Promise<{ width: number; height: number; rgba: Uint8ClampedArray }> {
  const blob = new Blob([bytes]);
  const bitmap = await createImageBitmap(blob);
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
  const ctx = canvas.getContext("2d");
  if (ctx === null) throw new Error("OffscreenCanvas 2d context unavailable");
  ctx.drawImage(bitmap, 0, 0);
  const imageData = ctx.getImageData(0, 0, bitmap.width, bitmap.height);
  return { width: bitmap.width, height: bitmap.height, rgba: imageData.data };
}
