import { useEffect, useRef, useState } from "react";
import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import { publishDiagnostics, type AppState, type SunPosition } from "./diagnostics";

/**
 * MapLibre demo tiles: vector basemap, no API key, no sign-up.
 * Data is Natural Earth (public domain). The style's own attribution string is
 * blank, so we state the source explicitly rather than shipping an empty credit.
 */
const STYLE_URL = "https://demotiles.maplibre.org/style.json";
const ATTRIBUTION =
  '<a href="https://maplibre.org/">MapLibre</a> demo tiles &middot; data <a href="https://www.naturalearthdata.com/">Natural Earth</a> (public domain)';

/**
 * SEAM — sun position.
 * Wave 2 replaces this body with `computeSunPosition` from `@opensun/solar`.
 * It returns null on purpose: the UI must show "unknown", never a made-up angle.
 */
function computeSunPosition(_when: Date, _lat: number, _lon: number): SunPosition | null {
  return null;
}

function num(params: URLSearchParams, key: string, fallback: number): number {
  const raw = params.get(key);
  if (raw === null) return fallback;
  const parsed = Number(raw);
  return Number.isFinite(parsed) ? parsed : fallback;
}

function initialState(): AppState {
  const params = new URLSearchParams(window.location.search);
  const t = params.get("t");
  const when = t !== null && !Number.isNaN(Date.parse(t)) ? new Date(t) : new Date();
  return {
    timestampUtc: when.toISOString(),
    center: { lat: num(params, "lat", 48.1372), lon: num(params, "lon", 11.5756) },
    zoom: num(params, "zoom", 4),
  };
}

export function App(): React.ReactElement {
  const container = useRef<HTMLDivElement | null>(null);
  const [state, setState] = useState<AppState>(initialState);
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
    map.on("load", () => setMapLoaded(true));
    return () => map.remove();
    // Map is created once; camera params come from the URL and are not live-edited yet.
  }, []);

  const sun = computeSunPosition(new Date(state.timestampUtc), state.center.lat, state.center.lon);

  useEffect(() => {
    publishDiagnostics({
      ready: mapLoaded,
      state,
      mapLoaded,
      styleUrl: STYLE_URL,
      attribution: () =>
        document.querySelector(".maplibregl-ctrl-attrib-inner")?.textContent?.trim() ?? null,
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
            setState({ ...state, timestampUtc: new Date(parsed).toISOString() });
          }}
        />
        <div data-testid="sun" style={{ marginTop: 6, color: "#555" }}>
          Sun: {sun === null ? "not computed yet" : `az ${sun.azimuthRad} alt ${sun.altitudeRad}`}
        </div>
      </div>
    </>
  );
}
