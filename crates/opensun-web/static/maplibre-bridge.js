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

function convertLonLatAltToMercatorF32(rawF32) {
  if (!rawF32 || rawF32.length < 7 || !window.maplibregl?.MercatorCoordinate) {
    return new Float32Array(0);
  }
  const out = new Float32Array(rawF32.length);
  for (let i = 0; i + 6 < rawF32.length; i += 7) {
    const mc = window.maplibregl.MercatorCoordinate.fromLngLat(
      [rawF32[i], rawF32[i + 1]],
      rawF32[i + 2],
    );
    out[i] = mc.x;
    out[i + 1] = mc.y;
    out[i + 2] = mc.z;
    out[i + 3] = rawF32[i + 3];
    out[i + 4] = rawF32[i + 4];
    out[i + 5] = rawF32[i + 5];
    out[i + 6] = rawF32[i + 6];
  }
  return out;
}

function createSurface3dCustomLayer(state) {
  let program = null;
  let buffer = null;
  let posLoc = -1;
  let colorLoc = -1;
  let matrixLoc = null;

  return {
    id: "opensun-3d-surfaces",
    type: "custom",
    renderingMode: "3d",
    onAdd(_map, gl) {
      try {
        const vs = gl.createShader(gl.VERTEX_SHADER);
        gl.shaderSource(
          vs,
          "attribute vec3 a_pos; attribute vec4 a_color; uniform mat4 u_matrix; varying vec4 v_color; void main() { gl_Position = u_matrix * vec4(a_pos, 1.0); v_color = a_color; }",
        );
        gl.compileShader(vs);
        const fs = gl.createShader(gl.FRAGMENT_SHADER);
        gl.shaderSource(
          fs,
          "precision mediump float; varying vec4 v_color; void main() { gl_FragColor = v_color; }",
        );
        gl.compileShader(fs);
        if (!gl.getShaderParameter(vs, gl.COMPILE_STATUS) || !gl.getShaderParameter(fs, gl.COMPILE_STATUS)) {
          return;
        }
        const prog = gl.createProgram();
        gl.attachShader(prog, vs);
        gl.attachShader(prog, fs);
        gl.linkProgram(prog);
        if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
          return;
        }
        program = prog;
        posLoc = gl.getAttribLocation(prog, "a_pos");
        colorLoc = gl.getAttribLocation(prog, "a_color");
        matrixLoc = gl.getUniformLocation(prog, "u_matrix");
        buffer = gl.createBuffer();
      } catch {
        program = null;
      }
    },
    render(gl, args) {
      if (!state.surface3dVisible || !program || !buffer) return;
      const verts = state.surface3dMercatorF32;
      if (!verts || verts.length < 21) return;
      const mat =
        args?.defaultProjectionData?.mainMatrix ??
        args?.modelViewProjectionMatrix ??
        args;
      if (!mat || mat.length !== 16) return;
      try {
        gl.useProgram(program);
        gl.uniformMatrix4fv(matrixLoc, false, mat);
        gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
        if (state.surface3dDirty) {
          gl.bufferData(gl.ARRAY_BUFFER, verts, gl.DYNAMIC_DRAW);
          state.surface3dDirty = false;
        }
        const stride = 7 * 4;
        if (posLoc >= 0) {
          gl.enableVertexAttribArray(posLoc);
          gl.vertexAttribPointer(posLoc, 3, gl.FLOAT, false, stride, 0);
        }
        if (colorLoc >= 0) {
          gl.enableVertexAttribArray(colorLoc);
          gl.vertexAttribPointer(colorLoc, 4, gl.FLOAT, false, stride, 3 * 4);
        }
        gl.enable(gl.DEPTH_TEST);
        gl.enable(gl.BLEND);
        gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
        gl.drawArrays(gl.TRIANGLES, 0, Math.floor(verts.length / 7));
      } catch {
        // never disrupt MapLibre render loop on fallback drivers
      }
    },
  };
}

function installOpenSunLayers(map) {
  const st = map.__opensunState;
  if (!st || map.getSource("opensun-buildings")) return;

  map.addSource("opensun-grid", { type: "geojson", data: st.sources["opensun-grid"] ?? EMPTY_FC });
  map.addLayer({
    id: "opensun-grid-fill",
    type: "fill",
    source: "opensun-grid",
    layout: { visibility: st.gridVisible ? "visible" : "none" },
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
      visibility: st.gridVisible ? "visible" : "none",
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

  map.addSource("opensun-shadows", { type: "geojson", data: st.sources["opensun-shadows"] ?? EMPTY_FC });
  map.addLayer({
    id: "opensun-shadows-fill",
    type: "fill",
    source: "opensun-shadows",
    paint: {
      "fill-color": "#1a202c",
      "fill-opacity": ["coalesce", ["get", "opacity"], 0.35],
    },
  });

  map.addSource("opensun-buildings", { type: "geojson", data: st.sources["opensun-buildings"] ?? EMPTY_FC });
  map.addLayer({
    id: "opensun-buildings-fill",
    type: "fill-extrusion",
    source: "opensun-buildings",
    paint: {
      "fill-extrusion-base": ["get", "baseHeight"],
      "fill-extrusion-height": ["get", "roofHeight"],
      "fill-extrusion-opacity": 0.85,
      "fill-extrusion-color": st.heightQualityColorMatch,
    },
  });

  map.addSource("opensun-vegetation", { type: "geojson", data: st.sources["opensun-vegetation"] ?? EMPTY_FC });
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

  map.addLayer(createSurface3dCustomLayer(st));

  map.addSource("opensun-surface-solar", {
    type: "geojson",
    data: st.sources["opensun-surface-solar"] ?? EMPTY_FC,
  });
  map.addLayer({
    id: "opensun-surface-solar-label",
    type: "symbol",
    source: "opensun-surface-solar",
    layout: {
      visibility: st.surfaceLabelsVisible ? "visible" : "none",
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

  map.addSource("opensun-sunpath", { type: "geojson", data: st.sources["opensun-sunpath"] ?? EMPTY_FC });
  map.addLayer({
    id: "opensun-sunpath-line",
    type: "line",
    source: "opensun-sunpath",
    filter: ["==", ["geometry-type"], "LineString"],
    layout: { visibility: st.sunPathVisible ? "visible" : "none" },
    paint: {
      "line-color": [
        "match",
        ["get", "kind"],
        "active", "#d97706",
        "summer", "#dc2626",
        "winter", "#2563eb",
        "ray", "#f59e0b",
        "#64748b",
      ],
      "line-width": [
        "match",
        ["get", "kind"],
        "active", 3.0,
        "ray", 2.2,
        1.5,
      ],
    },
  });
  map.addLayer({
    id: "opensun-sunpath-label",
    type: "symbol",
    source: "opensun-sunpath",
    filter: ["==", ["geometry-type"], "Point"],
    layout: {
      visibility: st.sunPathVisible ? "visible" : "none",
      "text-field": ["get", "label"],
      "text-size": 13,
      "text-font": ["Noto Sans Regular"],
    },
    paint: {
      "text-color": "#0f172a",
      "text-halo-color": "#fff",
      "text-halo-width": 1.6,
    },
  });

  map.addSource("opensun-quality", { type: "geojson", data: st.sources["opensun-quality"] ?? EMPTY_FC });
  map.addLayer({
    id: "opensun-quality-fill",
    type: "fill-extrusion",
    source: "opensun-quality",
    layout: { visibility: st.qualityVisible ? "visible" : "none" },
    paint: {
      "fill-extrusion-base": ["get", "roofHeight"],
      "fill-extrusion-height": ["+", ["get", "roofHeight"], 1.5],
      "fill-extrusion-color": st.qualityClassColorMatch,
      "fill-extrusion-opacity": 0.95,
    },
  });
  map.addLayer({
    id: "opensun-quality-label",
    type: "symbol",
    source: "opensun-quality",
    layout: {
      visibility: st.qualityVisible ? "visible" : "none",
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

  if (st.terrain3dEnabled) {
    applyTerrain3dToStyle(map, true);
  }
}

function applyTerrain3dToStyle(map, enabled) {
  try {
    if (enabled) {
      if (!map.getSource("opensun-terrain-dem")) {
        map.addSource("opensun-terrain-dem", {
          type: "raster-dem",
          tiles: ["https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png"],
          encoding: "terrarium",
          tileSize: 256,
          maxzoom: 14,
        });
      }
      map.setTerrain({ source: "opensun-terrain-dem", exaggeration: 1.0 });
    } else if (typeof map.setTerrain === "function") {
      map.setTerrain(null);
    }
  } catch {
    // ignore if offline or style still transitioning
  }
}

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

  map.__opensunState = {
    styleUrl,
    heightQualityColorMatch,
    qualityClassColorMatch,
    sources: {},
    qualityVisible: false,
    gridVisible: false,
    sunPathVisible: false,
    surfaceLabelsVisible: false,
    surface3dVisible: true,
    surface3dMercatorF32: new Float32Array(0),
    surface3dDirty: false,
    terrain3dEnabled: false,
  };

  map.on("load", () => {
    installOpenSunLayers(map);
    onLoad();
  });

  map.on("style.load", () => {
    installOpenSunLayers(map);
  });

  map.on("error", (e) => {
    if (e && e.sourceId === "opensun-terrain-dem" && typeof map.setTerrain === "function") {
      try {
        map.setTerrain(null);
      } catch {
        // ignore cleanup race
      }
    }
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
  const parsed = JSON.parse(geojsonJson);
  if (map.__opensunState) {
    map.__opensunState.sources[sourceId] = parsed;
  }
  const source = map.getSource(sourceId);
  if (!source) return;
  source.setData(parsed);
}

export function setQualityOverlayVisibility(map, visible) {
  if (!map) return;
  if (map.__opensunState) map.__opensunState.qualityVisible = Boolean(visible);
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
  if (map.__opensunState) map.__opensunState.gridVisible = Boolean(visible);
  const vis = visible ? "visible" : "none";
  if (map.getLayer("opensun-grid-fill")) {
    map.setLayoutProperty("opensun-grid-fill", "visibility", vis);
  }
  if (map.getLayer("opensun-grid-label")) {
    map.setLayoutProperty("opensun-grid-label", "visibility", vis);
  }
}

export function setSunPathOverlayVisibility(map, visible) {
  if (!map) return;
  if (map.__opensunState) map.__opensunState.sunPathVisible = Boolean(visible);
  const vis = visible ? "visible" : "none";
  if (map.getLayer("opensun-sunpath-line")) {
    map.setLayoutProperty("opensun-sunpath-line", "visibility", vis);
  }
  if (map.getLayer("opensun-sunpath-label")) {
    map.setLayoutProperty("opensun-sunpath-label", "visibility", vis);
  }
}

export function setSurfaceSolarLabelsVisibility(map, visible) {
  if (!map) return;
  if (map.__opensunState) map.__opensunState.surfaceLabelsVisible = Boolean(visible);
  const vis = visible ? "visible" : "none";
  if (map.getLayer("opensun-surface-solar-label")) {
    map.setLayoutProperty("opensun-surface-solar-label", "visibility", vis);
  }
}

export function setSurface3dOverlay(map, visible, verticesF32) {
  if (!map || !map.__opensunState) return;
  map.__opensunState.surface3dVisible = Boolean(visible);
  map.__opensunState.surface3dMercatorF32 = convertLonLatAltToMercatorF32(verticesF32);
  map.__opensunState.surface3dDirty = true;
  map.triggerRepaint();
}

export function setBasemapStyle(map, styleUrl) {
  if (!map || !map.__opensunState) return;
  if (map.__opensunState.styleUrl === styleUrl) return;
  map.__opensunState.styleUrl = styleUrl;
  map.setStyle(styleUrl);
}

export function setTerrain3d(map, enabled, pitchDeg) {
  if (!map || !map.__opensunState) return;
  map.__opensunState.terrain3dEnabled = Boolean(enabled);
  applyTerrain3dToStyle(map, Boolean(enabled));
  if (Number.isFinite(pitchDeg)) {
    map.easeTo({ pitch: pitchDeg, duration: 0 });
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
