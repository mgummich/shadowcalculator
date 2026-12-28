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

export async function readFileAsText(file) {
  try {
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
