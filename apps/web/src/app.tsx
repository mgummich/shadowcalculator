import { useEffect, useRef, useState } from "react";
import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import { getSunPosition } from "@opensun/solar";
import {
  intervalStats,
  measureRafCadence,
  publishDiagnostics,
  type AppState,
  type FrameSample,
  type SunPosition,
} from "./diagnostics";

/**
 * MapLibre demo tiles: vector basemap, no API key, no sign-up.
 * Data is Natural Earth (public domain). The style's own attribution string is
 * blank (" "), so we state every source ourselves.
 * Wave 2 pushes its OSM / DEM sources onto this list; the control renders whatever is here.
 */
const STYLE_URL = "https://demotiles.maplibre.org/style.json";
const ATTRIBUTIONS: readonly { label: string; href: string }[] = [
  { label: "MapLibre demo tiles", href: "https://maplibre.org/" },
  { label: "Natural Earth (public domain)", href: "https://www.naturalearthdata.com/" },
  { label: "Licences", href: "licenses/maplibre-gl-LICENSE.txt" },
];
const ATTRIBUTION = ATTRIBUTIONS.map((a) => `<a href="${a.href}">${a.label}</a>`).join(" &middot; ");

const RAD_TO_DEG = 180 / Math.PI;

/**
 * SEAM — sun position. The app owns no physics: this is the single call site into
 * `@opensun/solar` (NREL SPA, validated against pvlib). Degrees only at this UI edge.
 */
function computeSunPosition(when: Date, lat: number, lon: number): SunPosition {
  const { azimuth, altitude } = getSunPosition({
    latitude: lat,
    longitude: lon,
    timestamp: when.getTime(),
  });
  return {
    azimuthRad: azimuth,
    altitudeRad: altitude,
    azimuthDeg: azimuth * RAD_TO_DEG,
    altitudeDeg: altitude * RAD_TO_DEG,
  };
}

const DEFAULTS = { lat: 48.1372, lon: 11.5756, zoom: 4 };

/**
 * URL parameters are a trust boundary: anything out of range is rejected and reported,
 * never clamped into a plausible-looking value.
 */
function parseParams(search: string): { state: AppState; errors: string[] } {
  const p = new URLSearchParams(search);
  const errors: string[] = [];

  const bounded = (key: "lat" | "lon" | "zoom", min: number, max: number): number => {
    const raw = p.get(key);
    if (raw === null) return DEFAULTS[key];
    const value = Number(raw);
    if (!Number.isFinite(value) || value < min || value > max) {
      errors.push(`${key}=${raw} is not a number in [${min}, ${max}]; using ${DEFAULTS[key]}`);
      return DEFAULTS[key];
    }
    return value;
  };

  const t = p.get("t");
  let when = new Date();
  if (t !== null) {
    const parsed = Date.parse(t);
    if (Number.isNaN(parsed)) errors.push(`t=${t} is not an ISO-8601 instant; using the current time`);
    else when = new Date(parsed);
  }

  return {
    state: {
      timestampUtc: when.toISOString(),
      center: { lat: bounded("lat", -90, 90), lon: bounded("lon", -180, 180) },
      zoom: bounded("zoom", 0, 24),
    },
    errors,
  };
}

/**
 * Real throughput: count MapLibre's own `render` events while the camera is actually
 * moving. rAF cadence is sampled alongside purely as the vsync ceiling — on its own it
 * says nothing about whether the app drew anything.
 */
async function sampleFrames(map: maplibregl.Map, durationMs: number): Promise<FrameSample> {
  const times: number[] = [];
  const onRender = (): void => void times.push(performance.now());
  const home = { center: map.getCenter(), zoom: map.getZoom() };
  map.on("render", onRender);
  const start = performance.now();
  map.easeTo({
    center: [home.center.lng + 4, home.center.lat + 2],
    zoom: home.zoom + 1,
    duration: durationMs,
    essential: true,
  });
  const rafCadenceFps = await measureRafCadence(durationMs);
  const elapsed = performance.now() - start;
  map.off("render", onRender);
  map.jumpTo(home); // restore, so a screenshot taken after a sample is still the scenario's

  const { mean, p95 } = intervalStats(times);
  return {
    durationMs: elapsed,
    renders: times.length,
    renderFps: (times.length / elapsed) * 1000,
    renderFrameTimeMsMean: mean,
    renderFrameTimeMsP95: p95,
    rafCadenceFps,
  };
}

export function App(): React.ReactElement {
  const container = useRef<HTMLDivElement | null>(null);
  const mapRef = useRef<maplibregl.Map | null>(null);
  const [{ state, errors: paramErrors }, setParsed] = useState(() => parseParams(window.location.search));
  const [mapLoaded, setMapLoaded] = useState(false);

  useEffect(() => {
    if (container.current === null) return;
    const map = new maplibregl.Map({
      container: container.current,
      style: STYLE_URL,
      center: [state.center.lon, state.center.lat],
      zoom: state.zoom,
      attributionControl: { compact: false, customAttribution: ATTRIBUTION },
      fadeDuration: 0,
    });
    mapRef.current = map;
    map.on("load", () => setMapLoaded(true));
    return () => {
      mapRef.current = null;
      map.remove();
    };
    // Map is created once; camera params come from the URL and are not live-edited yet.
  }, []);

  const sun = computeSunPosition(new Date(state.timestampUtc), state.center.lat, state.center.lon);

  useEffect(() => {
    publishDiagnostics({
      ready: mapLoaded,
      state,
      paramErrors,
      mapLoaded,
      styleUrl: STYLE_URL,
      attribution: () =>
        document.querySelector(".maplibregl-ctrl-attrib-inner")?.textContent?.trim() ?? null,
      renderedFeatureCount: () => mapRef.current?.queryRenderedFeatures().length ?? null,
      sampleFrames: (ms) => (mapRef.current === null ? Promise.resolve(null) : sampleFrames(mapRef.current, ms)),
      sun,
    });
  });

  return (
    <>
      <div ref={container} style={{ position: "absolute", inset: 0 }} />
      <div
        style={{
          position: "absolute",
          top: 12,
          left: 12,
          zIndex: 1,
          background: "rgba(255,255,255,0.92)",
          padding: "10px 12px",
          borderRadius: 6,
          font: "13px system-ui, sans-serif",
          boxShadow: "0 1px 4px rgba(0,0,0,0.3)",
        }}
      >
        <label htmlFor="when" style={{ display: "block", marginBottom: 4 }}>
          Time (UTC)
        </label>
        <input
          id="when"
          data-testid="datetime"
          type="datetime-local"
          value={state.timestampUtc.slice(0, 16)}
          onChange={(e) => {
            const parsed = Date.parse(`${e.target.value}:00Z`);
            if (Number.isNaN(parsed)) return;
            setParsed((prev) => ({
              ...prev,
              state: { ...prev.state, timestampUtc: new Date(parsed).toISOString() },
            }));
          }}
        />
        <div data-testid="sun" style={{ marginTop: 6, color: "#555" }}>
          Sun: azimuth {sun.azimuthDeg.toFixed(2)}° · altitude {sun.altitudeDeg.toFixed(2)}°
        </div>
        {paramErrors.length > 0 && (
          <ul data-testid="param-errors" style={{ margin: "8px 0 0", paddingLeft: 18, color: "#a00" }}>
            {paramErrors.map((e) => (
              <li key={e}>{e}</li>
            ))}
          </ul>
        )}
      </div>
    </>
  );
}
