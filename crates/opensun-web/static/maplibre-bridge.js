// Thin DOM / WebGL / MapLibre / Fetch / OffscreenCanvas bridge for `opensun-web` (Rust/WASM).
// Contains zero scientific, solar, geometry, conflation, or quality logic.

const capturedErrors = [];
const capturedRejections = [];

window.addEventListener("error", (e) => {
  capturedErrors.push(
    e.error instanceof Error ? `${e.error.name}: ${e.error.message}` : String(e.message),
  );
});

window.addEventListener("unhandledrejection", (e) => {
  capturedRejections.push(
    String(
      e.reason instanceof Error ? (e.reason.stack ?? e.reason.message) : e.reason,
    ),
  );
});

let rustCollect = null;
let rustWaitForPaint = null;
let resolveBootReady = null;
const bootReady = new Promise((resolve) => {
  resolveBootReady = resolve;
});

window.__opensun = {
  async collect(frameSampleMs = 1000) {
    await bootReady;
    if (rustCollect === null) return null;
    const ms = frameSampleMs === undefined ? 1000 : Number(frameSampleMs);
    return await rustCollect(Number.isFinite(ms) ? ms : 0);
  },
  async waitForPaint() {
    await bootReady;
    if (rustWaitForPaint === null) return false;
    return Boolean(await rustWaitForPaint());
  },
};

export function registerDiagnosticsCallbacks(onCollect, onWaitForPaint) {
  rustCollect = onCollect;
  rustWaitForPaint = onWaitForPaint;
  if (resolveBootReady !== null) {
    resolveBootReady();
    resolveBootReady = null;
  }
}

export function getCapturedErrors() {
  return [...capturedErrors];
}

export function getCapturedRejections() {
  return [...capturedRejections];
}

const EMPTY_FC = { type: "FeatureCollection", features: [] };

export function createMap(
  container,
  styleUrl,
  lon,
  lat,
  zoom,
  heightQualityColorMatchJson,
  qualityClassColorMatchJson,
  onLoad,
  onClick,
  onUserMoveEnd,
) {
  const heightQualityColorMatch = JSON.parse(heightQualityColorMatchJson);
  const qualityClassColorMatch = JSON.parse(qualityClassColorMatchJson);
  const map = new window.maplibregl.Map({
    container,
    style: styleUrl,
    center: [lon, lat],
    zoom,
    attributionControl: false,
    fadeDuration: 0,
  });

  map.on("load", () => {
    map.addSource("opensun-grid", { type: "geojson", data: EMPTY_FC });
    map.addLayer({
      id: "opensun-grid-fill",
      type: "fill",
      source: "opensun-grid",
      layout: { visibility: "none" },
      paint: {
        "fill-color": [
          "match",
          ["get", "tier"],
          "tier-0", "#2c5282",
          "tier-1", "#3182ce",
          "tier-2", "#38a169",
          "tier-3", "#d69e2e",
          "tier-4", "#dd6b20",
          "#718096",
        ],
        "fill-opacity": 0.52,
        "fill-outline-color": "#1a202c",
      },
    });
    map.addLayer({
      id: "opensun-grid-label",
      type: "symbol",
      source: "opensun-grid",
      layout: {
        visibility: "none",
        "text-field": ["get", "label"],
        "text-size": 11,
        "text-font": ["Noto Sans Regular"],
      },
      paint: {
        "text-color": "#111",
        "text-halo-color": "#fff",
        "text-halo-width": 1.4,
      },
    });

    map.addSource("opensun-shadows", { type: "geojson", data: EMPTY_FC });
    map.addLayer({
      id: "opensun-shadows-fill",
      type: "fill",
      source: "opensun-shadows",
      paint: {
        "fill-color": "#1a202c",
        "fill-opacity": ["coalesce", ["get", "opacity"], 0.35],
      },
    });

    map.addSource("opensun-buildings", { type: "geojson", data: EMPTY_FC });
    map.addLayer({
      id: "opensun-buildings-fill",
      type: "fill-extrusion",
      source: "opensun-buildings",
      paint: {
        "fill-extrusion-base": ["get", "baseHeight"],
        "fill-extrusion-height": ["get", "roofHeight"],
        "fill-extrusion-opacity": 0.85,
        "fill-extrusion-color": heightQualityColorMatch,
      },
    });

    map.addSource("opensun-vegetation", { type: "geojson", data: EMPTY_FC });
    map.addLayer({
      id: "opensun-vegetation-fill",
      type: "fill-extrusion",
      source: "opensun-vegetation",
      paint: {
        "fill-extrusion-color": "#2f855a",
        "fill-extrusion-base": ["get", "baseHeight"],
        "fill-extrusion-height": ["get", "topHeight"],
        "fill-extrusion-opacity": 0.7,
      },
    });

    map.addSource("opensun-quality", { type: "geojson", data: EMPTY_FC });
    map.addLayer({
      id: "opensun-quality-fill",
      type: "fill-extrusion",
      source: "opensun-quality",
      layout: { visibility: "none" },
      paint: {
        "fill-extrusion-base": ["get", "roofHeight"],
        "fill-extrusion-height": ["+", ["get", "roofHeight"], 1.5],
        "fill-extrusion-color": qualityClassColorMatch,
        "fill-extrusion-opacity": 0.95,
      },
    });
    map.addLayer({
      id: "opensun-quality-label",
      type: "symbol",
      source: "opensun-quality",
      layout: {
        visibility: "none",
        "text-field": ["get", "qualityLabel"],
        "text-size": 14,
        "text-font": ["Noto Sans Regular"],
      },
      paint: {
        "text-color": "#111",
        "text-halo-color": "#fff",
        "text-halo-width": 1.5,
      },
    });

    onLoad();
  });

  map.on("click", (e) => {
    onClick(e.lngLat.lng, e.lngLat.lat);
  });

  map.on("moveend", (e) => {
    if (e && e.originalEvent) {
      const c = map.getCenter();
      onUserMoveEnd(c.lng, c.lat, map.getZoom());
    }
  });

  return map;
}

export function setSourceData(map, sourceId, geojsonJson) {
  if (!map) return;
  const source = map.getSource(sourceId);
  if (!source) return;
  source.setData(JSON.parse(geojsonJson));
}

export function setQualityOverlayVisibility(map, visible) {
  if (!map) return;
  const vis = visible ? "visible" : "none";
  if (map.getLayer("opensun-quality-fill")) {
    map.setLayoutProperty("opensun-quality-fill", "visibility", vis);
  }
  if (map.getLayer("opensun-quality-label")) {
    map.setLayoutProperty("opensun-quality-label", "visibility", vis);
  }
}

export function setGridOverlayVisibility(map, visible) {
  if (!map) return;
  const vis = visible ? "visible" : "none";
  if (map.getLayer("opensun-grid-fill")) {
    map.setLayoutProperty("opensun-grid-fill", "visibility", vis);
  }
  if (map.getLayer("opensun-grid-label")) {
    map.setLayoutProperty("opensun-grid-label", "visibility", vis);
  }
}

export async function getGridSourceData(map) {
  if (!map) return null;
  const source = map.getSource("opensun-grid");
  if (!source) return null;
  return await source.getData();
}

export async function getShadowSourceData(map) {
  if (!map) return null;
  const source = map.getSource("opensun-shadows");
  if (!source) return null;
  return await source.getData();
}

export function getCamera(map) {
  if (!map) return null;
  const c = map.getCenter();
  return { lat: c.lat, lon: c.lng, zoom: map.getZoom() };
}

export function flyToCenter(map, lon, lat, zoom) {
  if (!map) return;
  map.jumpTo({ center: [lon, lat], zoom });
}

export function queryRenderedFeatureCount(map) {
  if (!map) return null;
  return map.queryRenderedFeatures().length;
}

export function waitForPaint(map, timeoutMs = 5000) {
  if (!map) return Promise.resolve(false);
  return new Promise((resolve) => {
    let done = false;
    const finish = (painted) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      map.off("idle", onIdle);
      resolve(painted);
    };
    const onIdle = () => finish(true);
    const timer = setTimeout(() => finish(false), timeoutMs);
    requestAnimationFrame(() => {
      if (done) return;
      map.once("idle", onIdle);
      map.triggerRepaint();
    });
  });
}

function measureRafCadence(durationMs) {
  return new Promise((resolve) => {
    let ticks = 0;
    let start = null;
    const tick = (now) => {
      if (start === null) start = now;
      ticks++;
      if (now - start < durationMs) {
        requestAnimationFrame(tick);
      } else {
        resolve(now - start > 0 ? (ticks / (now - start)) * 1000 : 0);
      }
    };
    requestAnimationFrame(tick);
  });
}

export async function sampleFrames(map, durationMs) {
  if (!map || !(durationMs > 0)) return null;
  const idleRafCadenceFps = await measureRafCadence(durationMs);

  const times = [];
  const onRender = () => {
    times.push(performance.now());
  };
  const home = { center: map.getCenter(), zoom: map.getZoom() };
  map.on("render", onRender);
  const start = performance.now();
  map.easeTo({
    center: [home.center.lng + 4, home.center.lat + 2],
    zoom: home.zoom + 1,
    duration: durationMs,
    essential: true,
  });
  await new Promise((resolve) => setTimeout(resolve, durationMs));
  const elapsed = performance.now() - start;
  map.off("render", onRender);
  map.jumpTo(home);

  return {
    durationMs: elapsed,
    renderTimes: times,
    idleRafCadenceFps,
  };
}

function isTimeoutError(err) {
  const name = err instanceof Error ? err.name : "";
  return name === "TimeoutError" || name === "AbortError";
}

export async function fetchTextWithTimeout(url, method, body, timeoutMs) {
  let response;
  try {
    const init = {
      method,
      signal: AbortSignal.timeout(timeoutMs),
    };
    if (body !== null && body !== undefined) {
      init.headers = { "Content-Type": "text/plain;charset=UTF-8" };
      init.body = body;
    }
    response = await window.fetch(url, init);
  } catch (err) {
    return {
      ok: false,
      status: 0,
      retryAfter: null,
      text: "",
      timedOut: isTimeoutError(err),
      bodyReadError: false,
      error: err instanceof Error ? err.message : String(err),
    };
  }

  const retryAfter = response.headers.get("Retry-After");
  try {
    const text = await response.text();
    return {
      ok: true,
      status: response.status,
      retryAfter,
      text,
      timedOut: false,
      bodyReadError: false,
      error: null,
    };
  } catch (err) {
    return {
      ok: false,
      status: response.status,
      retryAfter,
      text: "",
      timedOut: isTimeoutError(err),
      bodyReadError: true,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

export function canDecodeImages() {
  return (
    typeof window.createImageBitmap === "function" &&
    typeof OffscreenCanvas !== "undefined"
  );
}

export async function fetchAndDecodeRgba(url, timeoutMs) {
  let response;
  try {
    response = await window.fetch(url, {
      signal: AbortSignal.timeout(timeoutMs),
    });
  } catch (err) {
    return {
      ok: false,
      width: 0,
      height: 0,
      rgba: null,
      status: 0,
      excerpt: "",
      timedOut: isTimeoutError(err),
      decodeError: false,
      error: err instanceof Error ? err.message : String(err),
    };
  }

  if (!response.ok) {
    let excerpt = "";
    try {
      excerpt = (await response.text()).trim().slice(0, 200);
    } catch {
      // body unreadable; report HTTP status alone
    }
    return {
      ok: false,
      width: 0,
      height: 0,
      rgba: null,
      status: response.status,
      excerpt,
      timedOut: false,
      decodeError: false,
      error: null,
    };
  }

  let bytes;
  try {
    bytes = await response.arrayBuffer();
  } catch (err) {
    return {
      ok: false,
      width: 0,
      height: 0,
      rgba: null,
      status: response.status,
      excerpt: "",
      timedOut: isTimeoutError(err),
      decodeError: false,
      error: `body could not be read: ${err instanceof Error ? err.message : String(err)}`,
    };
  }

  try {
    const bitmap = await window.createImageBitmap(new Blob([bytes]));
    const width = bitmap.width;
    const height = bitmap.height;
    const canvas = new OffscreenCanvas(width, height);
    const ctx = canvas.getContext("2d");
    if (ctx === null) {
      bitmap.close();
      throw new Error("OffscreenCanvas 2d context unavailable");
    }
    ctx.drawImage(bitmap, 0, 0);
    bitmap.close();
    const imageData = ctx.getImageData(0, 0, width, height);
    const rgba = new Uint8Array(
      imageData.data.buffer,
      imageData.data.byteOffset,
      imageData.data.byteLength,
    );
    return {
      ok: true,
      width,
      height,
      rgba,
      status: response.status,
      excerpt: "",
      timedOut: false,
      decodeError: false,
      error: null,
    };
  } catch (err) {
    return {
      ok: false,
      width: 0,
      height: 0,
      rgba: null,
      status: response.status,
      excerpt: "",
      timedOut: false,
      decodeError: true,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

const MAX_IMPORT_FILE_BYTES = 64 * 1024 * 1024;

export async function readFileAsText(file) {
  try {
    if (file && typeof file.size === "number" && file.size > MAX_IMPORT_FILE_BYTES) {
      return {
        ok: false,
        text: "",
        error: `file size (${(file.size / (1024 * 1024)).toFixed(1)} MiB) exceeds 64 MiB browser import limit`,
      };
    }
    const text = await file.text();
    return { ok: true, text, error: null };
  } catch (err) {
    return {
      ok: false,
      text: "",
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

export async function executeWebGpuSpatialGrid(
  wgslSource,
  workgroupCount,
  cellCount,
  headerU32,
  headerF32,
  cellsF32,
  raysF32,
  prismsF32,
  ringsU32,
  vertsF32,
  roofTrisF32,
  demHeightsF32,
) {
  if (!Number.isInteger(cellCount) || cellCount <= 0) {
    return {
      ok: false,
      outF32: null,
      error: `invalid spatial grid cellCount (${cellCount}); using CPU reference engine`,
    };
  }
  if (!Number.isInteger(workgroupCount) || workgroupCount <= 0) {
    return {
      ok: false,
      outF32: null,
      error: `invalid spatial grid workgroupCount (${workgroupCount}); using CPU reference engine`,
    };
  }
  if (typeof navigator === "undefined" || !navigator.gpu) {
    return {
      ok: false,
      outF32: null,
      error: "WebGPU unavailable (navigator.gpu absent); using CPU reference engine",
    };
  }

  const createdBuffers = [];
  let device = null;
  try {
    const adapter = await navigator.gpu.requestAdapter();
    if (!adapter) {
      return {
        ok: false,
        outF32: null,
        error: "WebGPU adapter unavailable; using CPU reference engine",
      };
    }
    device = await adapter.requestDevice();
    const maxBufferSize = device.limits?.maxBufferSize ?? 268_435_456;
    const maxStorageBinding = device.limits?.maxStorageBufferBindingSize ?? 134_217_728;
    const maxUniformBinding = device.limits?.maxUniformBufferBindingSize ?? 65_536;

    const assertBufferLimit = (byteLen, usage) => {
      if (byteLen > maxBufferSize) {
        throw new Error(`GPU buffer (${byteLen} B) exceeds device maxBufferSize (${maxBufferSize} B)`);
      }
      if ((usage & GPUBufferUsage.STORAGE) !== 0 && byteLen > maxStorageBinding) {
        throw new Error(
          `GPU storage buffer (${byteLen} B) exceeds device maxStorageBufferBindingSize (${maxStorageBinding} B)`,
        );
      }
      if ((usage & GPUBufferUsage.UNIFORM) !== 0 && byteLen > maxUniformBinding) {
        throw new Error(
          `GPU uniform buffer (${byteLen} B) exceeds device maxUniformBufferBindingSize (${maxUniformBinding} B)`,
        );
      }
    };

    const makeUploadBuffer = (typedArray, usage) => {
      const byteLen = Math.max(16, (typedArray.byteLength + 3) & ~3);
      assertBufferLimit(byteLen, usage);
      const buf = device.createBuffer({
        size: byteLen,
        usage,
        mappedAtCreation: true,
      });
      createdBuffers.push(buf);
      new Uint8Array(buf.getMappedRange()).set(
        new Uint8Array(typedArray.buffer, typedArray.byteOffset, typedArray.byteLength),
      );
      buf.unmap();
      return buf;
    };

    const shaderModule = device.createShaderModule({ code: wgslSource });
    if (typeof shaderModule.getCompilationInfo === "function") {
      const info = await shaderModule.getCompilationInfo();
      const errs = info.messages.filter((m) => m.type === "error");
      if (errs.length > 0) {
        return {
          ok: false,
          outF32: null,
          error: `WGSL compile error: ${errs.map((m) => m.message).join("; ")}`,
        };
      }
    }

    const b0 = makeUploadBuffer(headerU32, GPUBufferUsage.UNIFORM);
    const b1 = makeUploadBuffer(headerF32, GPUBufferUsage.UNIFORM);
    const b2 = makeUploadBuffer(cellsF32, GPUBufferUsage.STORAGE);
    const b3 = makeUploadBuffer(raysF32, GPUBufferUsage.STORAGE);
    const b4 = makeUploadBuffer(prismsF32, GPUBufferUsage.STORAGE);
    const b5 = makeUploadBuffer(ringsU32, GPUBufferUsage.STORAGE);
    const b6 = makeUploadBuffer(vertsF32, GPUBufferUsage.STORAGE);
    const b7 = makeUploadBuffer(roofTrisF32, GPUBufferUsage.STORAGE);
    const b8 = makeUploadBuffer(demHeightsF32, GPUBufferUsage.STORAGE);

    const outByteLen = Math.max(8, cellCount * 8);
    assertBufferLimit(outByteLen, GPUBufferUsage.STORAGE);
    const outBuf = device.createBuffer({
      size: outByteLen,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC,
    });
    createdBuffers.push(outBuf);

    const stagingBuf = device.createBuffer({
      size: outByteLen,
      usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST,
    });
    createdBuffers.push(stagingBuf);

    const pipeline = await device.createComputePipelineAsync({
      layout: "auto",
      compute: { module: shaderModule, entryPoint: "main" },
    });

    const bindGroup = device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: b0 } },
        { binding: 1, resource: { buffer: b1 } },
        { binding: 2, resource: { buffer: b2 } },
        { binding: 3, resource: { buffer: b3 } },
        { binding: 4, resource: { buffer: b4 } },
        { binding: 5, resource: { buffer: b5 } },
        { binding: 6, resource: { buffer: b6 } },
        { binding: 7, resource: { buffer: b7 } },
        { binding: 8, resource: { buffer: b8 } },
        { binding: 9, resource: { buffer: outBuf } },
      ],
    });

    const encoder = device.createCommandEncoder();
    const pass = encoder.beginComputePass();
    pass.setPipeline(pipeline);
    pass.setBindGroup(0, bindGroup);
    pass.dispatchWorkgroups(Math.max(1, workgroupCount));
    pass.end();
    encoder.copyBufferToBuffer(outBuf, 0, stagingBuf, 0, cellCount * 8);
    device.queue.submit([encoder.finish()]);

    await stagingBuf.mapAsync(GPUMapMode.READ);
    const mapped = stagingBuf.getMappedRange(0, cellCount * 8);
    const outF32 = new Float32Array(mapped.slice(0));
    stagingBuf.unmap();

    return { ok: true, outF32, error: null };
  } catch (err) {
    return {
      ok: false,
      outF32: null,
      error: err instanceof Error ? err.message : String(err),
    };
  } finally {
    for (const buf of createdBuffers) {
      try {
        buf.destroy();
      } catch {
        // ignore cleanup error
      }
    }
    if (device && typeof device.destroy === "function") {
      try {
        device.destroy();
      } catch {
        // ignore cleanup error
      }
    }
  }
}
