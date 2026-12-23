import { useEffect, useMemo, useRef, useState } from "react";
import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import { getSunPosition } from "@opensun/solar";
import {
  analyzePoint,
  bboxAround,
  loadScene,
  solarDayWindow,
  type LoadedScene,
  type PointAnalysis,
  type SourceInfo,
  type SunAngles,
} from "@opensun/analysis";
import { projectedShadows } from "@opensun/shadow-cpu";
import type { BuildingObstacle, DataQualityResult, DataSourceRef, Failure, HeightQuality } from "@opensun/data-model";
import {
  buildingsQualityToGeoJson,
  buildingsToGeoJson,
  QUALITY_CLASS_LABEL,
  shadowsToGeoJson,
  type QualityClass,
  type ShadowSkippedCount,
} from "./map-geojson";
import { verifyScene, VERIFY_SCENE_IDS } from "./verify-scenes";
import {
  intervalStats,
  measureRafCadence,
  publishDiagnostics,
  type AppState,
  type FrameSample,
  type SunPosition,
} from "./diagnostics";
import { decodeImageBitmap } from "./image-decode";

/**
 * MapLibre demo tiles: vector basemap, no API key, no sign-up.
 * Data is Natural Earth (public domain). The style's own attribution string is
 * blank (" "), so we state every source ourselves. Buildings/terrain sources
 * actually in use for the current scene are appended dynamically — see
 * `buildAttribution`.
 */
const STYLE_URL = "https://demotiles.maplibre.org/style.json";
const BASE_ATTRIBUTIONS: readonly { label: string; href: string }[] = [
  { label: "MapLibre demo tiles", href: "https://maplibre.org/" },
  { label: "Natural Earth (public domain)", href: "https://www.naturalearthdata.com/" },
  { label: "Licences", href: "licenses/maplibre-gl-LICENSE.txt" },
];
/** AWS Terrain Tiles carry no single licence: every covering source must be named (docs/LICENSING.md). */
const TILEZEN_ATTRIBUTION_EXAMPLES =
  'e.g. "3DEP data courtesy of the U.S. Geological Survey", "SRTM data courtesy of the U.S. Geological Survey", ' +
  '"© Kartverket", "© Commonwealth of Australia (Geoscience Australia) 2017", ' +
  '"Contains information licensed under the Open Government Licence – Canada", ' +
  '"© Environment Agency copyright and/or database right 2015"';

type Credit = { readonly label: string; readonly href: string };

/**
 * The credits to display for the sources actually IN USE. A "failed" fetch
 * contributed no data, so it is not credited here — it is reported as a failure
 * elsewhere in the UI. Returns data, not markup: the links are rendered as JSX,
 * so a source label can never become HTML.
 */
function buildAttribution(sources: readonly SourceInfo[]): Credit[] {
  const credits: Credit[] = [...BASE_ATTRIBUTIONS];
  const loaded = (kind: SourceInfo["kind"]): boolean =>
    sources.some((s) => s.kind === kind && s.status === "loaded");
  if (loaded("buildings")) {
    credits.push({
      label: "© OpenStreetMap contributors, data available under the Open Database License (ODbL)",
      href: "https://www.openstreetmap.org/copyright",
    });
  }
  if (loaded("terrain")) {
    credits.push({
      label: `AWS Terrain Tiles: full per-tile attribution list (${TILEZEN_ATTRIBUTION_EXAMPLES}, etc.)`,
      href: "https://github.com/tilezen/joerd/blob/master/docs/attribution.md",
    });
  }
  return credits;
}

const RAD_TO_DEG = 180 / Math.PI;
const HEIGHT_QUALITY_COLORS: Record<HeightQuality, string> = {
  surveyed: "#2b6cb0",
  explicit: "#38a169",
  derived: "#805ad5",
  levels: "#d69e2e",
  inferred: "#dd6b20",
  default: "#c53030",
};
const HEIGHT_QUALITY_LABELS: Record<HeightQuality, string> = {
  surveyed: "Surveyed",
  explicit: "Explicit height",
  derived: "Derived from source geometry",
  levels: "Estimated from storeys",
  inferred: "Inferred (guessed)",
  default: "Default (unknown)",
};

/**
 * MapLibre `match` expression over `heightQuality`, BUILT from
 * `HEIGHT_QUALITY_COLORS` so a tier can never be silently omitted from the paint: a
 * tier with no case falls through to the fallback colour and is then drawn as some
 * colour the legend does not list for it (which is exactly how `derived` used to
 * render as "Default (unknown)" red). Like the legend, this list is derived, not
 * maintained by hand.
 */
const heightQualityColorMatch = (): maplibregl.ExpressionSpecification =>
  ["match", ["get", "heightQuality"], ...Object.entries(HEIGHT_QUALITY_COLORS).flatMap(([quality, colour]) => [quality, colour]), HEIGHT_QUALITY_COLORS.default] as unknown as maplibregl.ExpressionSpecification;

/**
 * Quality overlay: five classes (deliverable 2). Colour is NOT the only channel —
 * every class also carries a distinct one-letter TEXT LABEL (`QUALITY_CLASS_LABEL`,
 * rendered as a MapLibre symbol layer) so the overlay reads without colour vision.
 */
const QUALITY_CLASS_COLORS: Record<QualityClass, string> = {
  authoritative: "#2b6cb0",
  derived: "#d69e2e",
  "inferred-default": "#dd6b20",
  conflict: "#9b2c2c",
  missing: "#718096",
};
const QUALITY_CLASS_WORDS: Record<QualityClass, string> = {
  authoritative: "Authoritative / explicit",
  derived: "Derived",
  "inferred-default": "Inferred / default",
  conflict: "Provider conflict",
  missing: "Missing / limited source",
};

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
  return toSunPosition({ azimuthRad: azimuth, altitudeRad: altitude });
}

/** Radians -> degrees at the display edge only. Never re-derives the angle itself. */
function toSunPosition(angles: SunAngles): SunPosition {
  return {
    azimuthRad: angles.azimuthRad,
    altitudeRad: angles.altitudeRad,
    azimuthDeg: angles.azimuthRad * RAD_TO_DEG,
    altitudeDeg: angles.altitudeRad * RAD_TO_DEG,
  };
}

const DEFAULTS = { lat: 48.1372, lon: 11.5756, zoom: 4 };

/**
 * URL parameters are a trust boundary. Only a plain decimal is accepted: bare Number()
 * reads "", "0x30" and " 48.1" as numbers, which is how Null Island gets back in.
 * Same rule as packages/provider-osm applies at its own boundary.
 */
const DECIMAL = /^[+-]?(\d+(\.\d*)?|\.\d+)$/;
/** A frozen instant must carry its offset; without one, Date.parse uses machine-local time. */
const HAS_OFFSET = /(Z|[+-]\d{2}:?\d{2})$/;

type ParsedState = AppState & { scene: string | null };

function parseParams(search: string): { state: ParsedState; errors: string[] } {
  const p = new URLSearchParams(search);
  const errors: string[] = [];

  /** Repeated parameters are ambiguous, not first-wins. */
  const single = (key: string): string | null => {
    const all = p.getAll(key);
    if (all.length > 1) {
      errors.push(`${key} given ${all.length} times (${all.join(", ")}); it must appear at most once`);
      return null;
    }
    return all[0] ?? null;
  };

  const bounded = (key: "lat" | "lon" | "zoom", min: number, max: number): number => {
    const raw = single(key);
    if (raw === null) return DEFAULTS[key];
    const value = Number(raw);
    if (!DECIMAL.test(raw) || !Number.isFinite(value) || value < min || value > max) {
      errors.push(`${key}=${raw} is not a decimal number in [${min}, ${max}]; using ${DEFAULTS[key]}`);
      return DEFAULTS[key];
    }
    return value;
  };

  const t = single("t");
  let when = new Date();
  if (t !== null) {
    const parsed = Date.parse(t);
    if (Number.isNaN(parsed)) {
      errors.push(`t=${t} is not an ISO-8601 instant; using the current time`);
    } else if (!HAS_OFFSET.test(t)) {
      errors.push(`t=${t} has no UTC offset, so it is not a fixed instant; append Z or ±HH:MM. Using the current time`);
    } else {
      when = new Date(parsed);
    }
  }

  let scene: string | null = null;
  const sceneRaw = single("scene");
  if (sceneRaw !== null) {
    if ((VERIFY_SCENE_IDS as readonly string[]).includes(sceneRaw)) {
      scene = sceneRaw;
    } else {
      errors.push(`scene=${sceneRaw} is not a known verify scene (${VERIFY_SCENE_IDS.join(", ")}); ignoring`);
    }
  }

  return {
    state: {
      timestampUtc: when.toISOString(),
      center: { lat: bounded("lat", -90, 90), lon: bounded("lon", -180, 180) },
      zoom: bounded("zoom", 0, 24),
      scene,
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
  const idleRafCadenceFps = await measureRafCadence(durationMs);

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
  await new Promise((resolve) => setTimeout(resolve, durationMs));
  const elapsed = performance.now() - start;
  map.off("render", onRender);
  map.jumpTo(home);

  const { mean, p95 } = intervalStats(times);
  return {
    durationMs: elapsed,
    renders: times.length,
    renderFps: (times.length / elapsed) * 1000,
    renderFrameTimeMsMean: mean,
    renderFrameTimeMsP95: p95,
    idleRafCadenceFps,
  };
}

/**
 * Resolves once the map has painted a frame that reflects every style change queued before
 * the call. Needed because a MapLibre style change reaches the canvas several render frames
 * after the React update that caused it: an e2e screenshot taken immediately after a UI
 * action captures the PREVIOUS state. Measured on the quality overlay toggle, the new
 * visibility only appears on the 4th `render` event after the checkbox change, so neither
 * one frame nor two rAFs is enough.
 *
 * `idle` fires at the end of a render that left nothing dirty, and `triggerRepaint()`
 * guarantees such a render happens, so this cannot return before the queued change is
 * painted. The rAF first lets any pending React passive effect apply its style change.
 *
 * Returns `false` when the map never became idle before the timeout (tiles still
 * arriving): the caller produced a screenshot of a possibly-partial frame and says so,
 * rather than a hang and rather than a silent success claim.
 */
function waitForPaint(map: maplibregl.Map, timeoutMs = 5000): Promise<boolean> {
  return new Promise((resolve) => {
    let done = false;
    const finish = (painted: boolean): void => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      map.off("idle", onIdle);
      resolve(painted);
    };
    const onIdle = (): void => finish(true);
    const timer = setTimeout(() => finish(false), timeoutMs);
    requestAnimationFrame(() => {
      if (done) return;
      map.once("idle", onIdle);
      map.triggerRepaint();
    });
  });
}

function failureText(f: { kind: string; detail: string }): string {
  return `${f.kind}: ${f.detail}`;
}

function fmtTime(ms: number): string {
  return new Date(ms).toISOString().slice(11, 16) + "Z";
}

/** ISO date only. Needed alongside `fmtTime` wherever a span can cross UTC midnight. */
function fmtDate(ms: number): string {
  return new Date(ms).toISOString().slice(0, 10);
}

/**
 * Time, dated when it falls on a different UTC date than `windowStartMs`. The
 * solar day is `lon/15`-offset from UTC, so a run can cross UTC midnight —
 * bare `HH:MMZ` bounds then read as an end before its start (e.g.
 * "19:00Z–06:00Z"). Dating only the bound that actually crossed keeps the
 * common case terse.
 */
function fmtBound(ms: number, windowStartMs: number): string {
  return fmtDate(ms) === fmtDate(windowStartMs) ? fmtTime(ms) : `${fmtDate(ms)} ${fmtTime(ms)}`;
}

/** `"default"` is the ONLY level that is a blanket fallback never measured for this object. */
function levelText(level: DataQualityResult["level"]): string {
  return level === "default" ? `${level} (fallback — not measured)` : level;
}

function sourceRefText(s: DataSourceRef): string {
  const parts = [s.provider];
  if (s.dataset !== undefined) parts.push(s.dataset);
  if (s.sourceId !== undefined) parts.push(`#${s.sourceId}`);
  return parts.join(" ");
}

/**
 * Plain-object quality summary for a selected building — used by both the inspector
 * panel and `window.__opensun.collect()` (deliverable 5), so e2e can assert on exact
 * field values instead of parsing rendered text.
 */
function buildingQualitySummary(b: BuildingObstacle) {
  return {
    id: b.id,
    provider: b.source.provider,
    mergedFromProviders: (b.mergedFrom ?? [b.source]).map((s) => s.provider),
    footprintLevel: b.quality?.footprint.level ?? null,
    height: {
      value: b.roofHeight - b.baseHeight,
      method: b.heightMethod ?? null,
      level: b.quality?.height.level ?? null,
      assumptions: b.quality?.height.assumptions ?? [],
    },
    roof: b.roof === undefined ? null : { shape: b.roof.shape, ridgeHeight: b.roof.ridgeHeight ?? null, level: b.roof.quality.level },
    conflicts: (b.conflicts ?? []).map((c) => ({
      field: c.field,
      reason: c.reason,
      selected: c.selected.provider,
      alternatives: c.alternatives.map((a) => a.source.provider),
    })),
  };
}

const BUILDINGS_SOURCE_ID = "opensun-buildings";
const BUILDINGS_LAYER_ID = "opensun-buildings-fill";
const SHADOWS_SOURCE_ID = "opensun-shadows";
const SHADOWS_LAYER_ID = "opensun-shadows-fill";
const QUALITY_SOURCE_ID = "opensun-quality";
const QUALITY_FILL_LAYER_ID = "opensun-quality-fill";
const QUALITY_LABEL_LAYER_ID = "opensun-quality-label";
const EMPTY_FC: GeoJSON.FeatureCollection = { type: "FeatureCollection", features: [] };

export function App(): React.ReactElement {
  const container = useRef<HTMLDivElement | null>(null);
  const mapRef = useRef<maplibregl.Map | null>(null);
  const [{ state, errors: paramErrors }, setParsed] = useState(() => parseParams(window.location.search));
  const [mapLoaded, setMapLoaded] = useState(false);

  const [observationPoint, setObservationPoint] = useState<{ lon: number; lat: number } | null>(null);
  const [lonInput, setLonInput] = useState("");
  const [latInput, setLatInput] = useState("");

  const [loadedScene, setLoadedScene] = useState<LoadedScene | null>(null);
  const [sceneLoading, setSceneLoading] = useState(false);
  const [sceneLoadError, setSceneLoadError] = useState<string | null>(null);
  const [shadowSkipped, setShadowSkipped] = useState<ShadowSkippedCount | null>(null);
  const [shadowFailure, setShadowFailure] = useState<string | null>(null);
  const [shadowLimitations, setShadowLimitations] = useState<readonly Failure[]>([]);

  const [analysis, setAnalysis] = useState<PointAnalysis | null>(null);
  const [analysisError, setAnalysisError] = useState<string | null>(null);

  // H-UI: quality/provenance inspector + overlay (deliverables 1-2). Rendering only —
  // neither the selection nor the overlay ever feeds back into loadScene/analyzePoint.
  const [selectedBuildingId, setSelectedBuildingId] = useState<string | null>(null);
  const [qualityOverlayOn, setQualityOverlayOn] = useState(false);

  const requestGeneration = useRef(0);

  // No animated time playback is implemented (see report), so prefers-reduced-motion
  // has nothing to gate: the app has no motion to suppress.

  // ---- Verify scenes: bundled, no network, no clock. ----
  useEffect(() => {
    if (state.scene === null) return;
    const vs = verifyScene(state.scene);
    if (vs === undefined) return; // unknown ids are already rejected in parseParams
    setLoadedScene(vs.loaded);
    setObservationPoint(vs.observationPoint);
    setLonInput(String(vs.observationPoint.lon));
    setLatInput(String(vs.observationPoint.lat));
    setSceneLoadError(null);
  }, [state.scene]);

  // ---- Map setup (once). ----
  useEffect(() => {
    if (container.current === null) return;
    const map = new maplibregl.Map({
      container: container.current,
      style: STYLE_URL,
      center: [state.center.lon, state.center.lat],
      zoom: state.zoom,
      attributionControl: false,
      fadeDuration: 0,
    });
    mapRef.current = map;

    map.on("load", () => {
      // Defensive: if this effect's cleanup ran and remounted before "load"
      // fired (e.g. a future double-mount source), mapRef.current would point
      // at a newer/dead map and adding sources here would either throw or
      // land on a map nobody reads from. Bail out unless this handler's map
      // is still the live one.
      if (mapRef.current !== map) return;
      map.addSource(SHADOWS_SOURCE_ID, { type: "geojson", data: EMPTY_FC });
      map.addLayer({
        id: SHADOWS_LAYER_ID,
        type: "fill",
        source: SHADOWS_SOURCE_ID,
        paint: { "fill-color": "#1a202c", "fill-opacity": 0.35 },
      });
      map.addSource(BUILDINGS_SOURCE_ID, { type: "geojson", data: EMPTY_FC });
      map.addLayer({
        id: BUILDINGS_LAYER_ID,
        type: "fill-extrusion",
        source: BUILDINGS_SOURCE_ID,
        paint: {
          "fill-extrusion-base": ["get", "baseHeight"],
          "fill-extrusion-height": ["get", "roofHeight"],
          "fill-extrusion-opacity": 0.85,
          "fill-extrusion-color": heightQualityColorMatch(),
        },
      });
      // Quality overlay (deliverable 2): a thin fill-extrusion CAP + a text-label layer,
      // OFF by default (`layout.visibility: "none"`). It is a `fill-extrusion` (base =
      // roofHeight, height = roofHeight + 1.5m) rather than a ground-level `fill` layer:
      // MapLibre draws fill-extrusions in their own depth-sorted 3D pass regardless of
      // style layer order, so a flat overlay at z=0 renders BEHIND the opaque buildings
      // layer's roof and is invisible. Sitting just above the roof avoids that. Colour is
      // a secondary cue only; the NON-COLOUR channel is the one-letter text label
      // (A/D/I/C/M — see `QUALITY_CLASS_LABEL` in map-geojson.ts), so the class reads
      // without colour.
      map.addSource(QUALITY_SOURCE_ID, { type: "geojson", data: EMPTY_FC });
      map.addLayer({
        id: QUALITY_FILL_LAYER_ID,
        type: "fill-extrusion",
        source: QUALITY_SOURCE_ID,
        layout: { visibility: "none" },
        paint: {
          "fill-extrusion-base": ["get", "roofHeight"],
          "fill-extrusion-height": ["+", ["get", "roofHeight"], 1.5],
          "fill-extrusion-color": [
            "match",
            ["get", "qualityClass"],
            "authoritative",
            QUALITY_CLASS_COLORS.authoritative,
            "derived",
            QUALITY_CLASS_COLORS.derived,
            "inferred-default",
            QUALITY_CLASS_COLORS["inferred-default"],
            "conflict",
            QUALITY_CLASS_COLORS.conflict,
            QUALITY_CLASS_COLORS.missing,
          ],
          "fill-extrusion-opacity": 0.95,
        },
      });
      map.addLayer({
        id: QUALITY_LABEL_LAYER_ID,
        type: "symbol",
        source: QUALITY_SOURCE_ID,
        layout: {
          visibility: "none",
          "text-field": ["get", "qualityLabel"],
          "text-size": 14,
          "text-font": ["Noto Sans Regular"],
        },
        paint: { "text-color": "#111", "text-halo-color": "#fff", "text-halo-width": 1.5 },
      });
      setMapLoaded(true);
    });

    map.on("click", (e) => {
      setObservationPoint({ lon: e.lngLat.lng, lat: e.lngLat.lat });
      setLonInput(e.lngLat.lng.toFixed(6));
      setLatInput(e.lngLat.lat.toFixed(6));
    });

    return () => {
      mapRef.current = null;
      setMapLoaded(false);
      map.remove();
    };
    // Map is created once; camera params come from the URL and are not live-edited yet.
  }, []);

  // ---- Buildings layer data. ----
  useEffect(() => {
    const map = mapRef.current;
    if (map === null || !mapLoaded) return;
    const source = map.getSource(BUILDINGS_SOURCE_ID) as maplibregl.GeoJSONSource | undefined;
    if (source === undefined) return;
    source.setData(loadedScene === null ? EMPTY_FC : (buildingsToGeoJson(loadedScene.scene.buildings) as never));
  }, [loadedScene, mapLoaded]);

  // ---- Quality overlay layer data (deliverable 2): rendering only, same buildings. ----
  useEffect(() => {
    const map = mapRef.current;
    if (map === null || !mapLoaded) return;
    const source = map.getSource(QUALITY_SOURCE_ID) as maplibregl.GeoJSONSource | undefined;
    if (source === undefined) return;
    source.setData(
      loadedScene === null ? EMPTY_FC : (buildingsQualityToGeoJson(loadedScene.scene.buildings) as never),
    );
  }, [loadedScene, mapLoaded]);

  // ---- Quality overlay visibility toggle. Never touches shadow/analysis state. ----
  useEffect(() => {
    const map = mapRef.current;
    if (map === null || !mapLoaded) return;
    const visibility = qualityOverlayOn ? "visible" : "none";
    map.setLayoutProperty(QUALITY_FILL_LAYER_ID, "visibility", visibility);
    map.setLayoutProperty(QUALITY_LABEL_LAYER_ID, "visibility", visibility);
  }, [qualityOverlayOn, mapLoaded]);

  // ---- Selection reset: a stale id from a previous scene must never resolve to the wrong building. ----
  useEffect(() => {
    if (selectedBuildingId === null) return;
    if (loadedScene?.scene.buildings.some((b) => b.id === selectedBuildingId) !== true) {
      setSelectedBuildingId(null);
    }
    // Only reruns when the scene itself changes; selectedBuildingId is read, not depended on,
    // so clicking a row does not immediately re-trigger this check against a stale closure.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loadedScene]);

  // ---- Shadow layer: recomputed whenever the scene or time changes. ----
  const timestampMs = Date.parse(state.timestampUtc);
  useEffect(() => {
    const map = mapRef.current;
    if (map === null || !mapLoaded) return;
    const source = map.getSource(SHADOWS_SOURCE_ID) as maplibregl.GeoJSONSource | undefined;
    if (source === undefined) return;
    if (loadedScene === null) {
      source.setData(EMPTY_FC);
      setShadowSkipped(null);
      setShadowFailure(null);
      setShadowLimitations([]);
      return;
    }
    const result = projectedShadows(loadedScene.scene, timestampMs, {
      ...(loadedScene.terrain === undefined ? {} : { terrain: loadedScene.terrain }),
    });
    if (!result.ok) {
      // Never silently swallow this: keep it in state so it reaches the UI and diagnostics.
      source.setData(EMPTY_FC);
      setShadowSkipped(null);
      setShadowFailure(failureText(result.failure));
      setShadowLimitations([]);
      return;
    }
    setShadowFailure(null);
    setShadowLimitations(result.value.limitations);
    // Sun at or below the horizon: never render a shadow layer that implies daylight.
    if (result.value.sun.altitudeRad <= 0) {
      source.setData(EMPTY_FC);
      setShadowSkipped(null);
      return;
    }
    const { geojson, skipped } = shadowsToGeoJson(loadedScene.scene.origin, result.value);
    source.setData(geojson as never);
    setShadowSkipped(skipped);
  }, [loadedScene, timestampMs, mapLoaded]);

  // ---- Point analysis: recomputed whenever the point, scene, or time changes. ----
  useEffect(() => {
    if (loadedScene === null || observationPoint === null) {
      setAnalysis(null);
      setAnalysisError(null);
      return;
    }
    try {
      const result = analyzePoint({
        loaded: loadedScene,
        lon: observationPoint.lon,
        lat: observationPoint.lat,
        timestamp: timestampMs,
      });
      if (result.ok) {
        setAnalysis(result.value);
        setAnalysisError(null);
      } else {
        setAnalysis(null);
        setAnalysisError(failureText(result.failure));
      }
    } catch (e) {
      // Never let an analysis exception reach the console (e2e fails on any console error).
      setAnalysis(null);
      setAnalysisError(e instanceof Error ? `${e.name}: ${e.message}` : String(e));
    }
  }, [loadedScene, observationPoint, timestampMs]);

  async function handleLoadDataHere(): Promise<void> {
    const map = mapRef.current;
    if (map === null || typeof window.fetch !== "function") return;
    const generation = ++requestGeneration.current;
    setSceneLoading(true);
    setSceneLoadError(null);
    try {
      const center = map.getCenter();
      const bbox = bboxAround(center.lng, center.lat, 500);
      const canDecode = typeof window.createImageBitmap === "function";
      const result = await loadScene({
        bbox,
        fetchImpl: window.fetch.bind(window),
        ...(canDecode ? { decodeImage: decodeImageBitmap } : {}),
      });
      // Loading is cancellable-by-supersession: discard a stale result, never merge it.
      if (generation !== requestGeneration.current) return;
      if (result.ok) {
        setLoadedScene(result.value);
        setSceneLoadError(null);
      } else {
        setSceneLoadError(failureText(result.failure));
      }
    } catch (e) {
      if (generation !== requestGeneration.current) return;
      setSceneLoadError(e instanceof Error ? `${e.name}: ${e.message}` : String(e));
    } finally {
      if (generation === requestGeneration.current) setSceneLoading(false);
    }
  }

  function handleSetPoint(): void {
    const lon = Number(lonInput);
    const lat = Number(latInput);
    if (!Number.isFinite(lon) || lon < -180 || lon > 180 || !Number.isFinite(lat) || lat < -90 || lat > 90) return;
    setObservationPoint({ lon, lat });
  }

  // Single source of truth: once an analysis exists, its `visibility.sun` (evaluated AT
  // the observation point) is authoritative. Only with no observation point does the
  // app derive its own sun position, and then at the point that matters — the
  // observation point if set, else the map centre.
  const sun =
    analysis !== null
      ? toSunPosition(analysis.visibility.sun)
      : computeSunPosition(
          new Date(state.timestampUtc),
          observationPoint?.lat ?? state.center.lat,
          observationPoint?.lon ?? state.center.lon,
        );

  const credits = buildAttribution(loadedScene?.sources ?? []);

  const dayWindow = useMemo(
    () => solarDayWindow(observationPoint?.lon ?? state.center.lon, timestampMs),
    [observationPoint, state.center.lon, timestampMs],
  );
  const sliderStepMs = (analysis?.exposure.intervalMinutes ?? 5) * 60000;

  useEffect(() => {
    publishDiagnostics({
      ready: mapLoaded,
      state,
      paramErrors,
      mapLoaded,
      styleUrl: STYLE_URL,
      attribution: () =>
        document.querySelector('[data-testid="attribution"]')?.textContent?.trim() ?? null,
      renderedFeatureCount: () => mapRef.current?.queryRenderedFeatures().length ?? null,
      camera: () => {
        const m = mapRef.current;
        if (m === null) return null;
        const c = m.getCenter();
        return { lat: c.lat, lon: c.lng, zoom: m.getZoom() };
      },
      sampleFrames: (ms) => (mapRef.current === null ? Promise.resolve(null) : sampleFrames(mapRef.current, ms)),
      waitForPaint: () => (mapRef.current === null ? Promise.resolve(false) : waitForPaint(mapRef.current)),
      shadowGeoJson: async () => {
        const map = mapRef.current;
        if (map === null) return null;
        const source = map.getSource(SHADOWS_SOURCE_ID) as maplibregl.GeoJSONSource | undefined;
        return source === undefined ? null : source.getData();
      },
      sun,
      obstacleCount: loadedScene?.buildingCount ?? null,
      terrainStatus: (() => {
        const t = loadedScene?.sources.find((s) => s.kind === "terrain");
        if (t === undefined) return null;
        return t.detail === undefined ? t.status : `${t.status}: ${t.detail}`;
      })(),
      providerFailures: [
        ...(loadedScene?.failures.map(failureText) ?? []),
        ...(analysis?.failures.map(failureText) ?? []),
        ...(sceneLoadError !== null ? [sceneLoadError] : []),
        ...(analysisError !== null ? [analysisError] : []),
        ...(shadowFailure !== null ? [shadowFailure] : []),
        ...shadowLimitations.map(failureText),
      ],
      queryTimingsMs: {
        ...(loadedScene === null
          ? {}
          : {
              sceneBuildingsMs: loadedScene.timingsMs.buildings,
              sceneTerrainMs: loadedScene.timingsMs.terrain,
              sceneTotalMs: loadedScene.timingsMs.total,
            }),
        ...(analysis === null
          ? {}
          : { analysisVisibilityMs: analysis.timingsMs.visibility, analysisExposureMs: analysis.timingsMs.exposure }),
      },
      analysis,
      quality: {
        selectedQuality: (() => {
          const b = loadedScene?.scene.buildings.find((x) => x.id === selectedBuildingId);
          return b === undefined ? null : buildingQualitySummary(b);
        })(),
        terrainModel: loadedScene?.terrainRef?.model ?? null,
        terrainResolutionMetres: loadedScene?.terrainRef?.resolutionMetres ?? null,
        conflictCount: loadedScene?.conflictCount ?? null,
        overlayOn: qualityOverlayOn,
      },
    });
  });

  return (
    <>
      <div ref={container} style={{ position: "absolute", inset: 0 }} />
      <div
        data-testid="attribution"
        style={{
          position: "absolute",
          right: 4,
          bottom: 2,
          zIndex: 1,
          maxWidth: "calc(100vw - 8px)",
          boxSizing: "border-box",
          background: "rgba(255,255,255,0.7)",
          padding: "0 4px",
          font: "11px system-ui, sans-serif",
          color: "#333",
        }}
      >
        {credits.map((c, i) => (
          <span key={c.href}>
            {i > 0 && " \u00b7 "}
            <a href={c.href} style={{ color: "#333" }}>
              {c.label}
            </a>
          </span>
        ))}
      </div>
      <div
        style={{
          position: "absolute",
          top: 12,
          left: 12,
          zIndex: 1,
          width: "min(380px, calc(100vw - 24px))",
          boxSizing: "border-box",
          maxHeight: "calc(100vh - 24px)",
          overflowY: "auto",
          background: "rgba(255,255,255,0.95)",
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
          style={{ minHeight: 44 }}
          onChange={(e) => {
            const parsed = Date.parse(`${e.target.value}:00Z`);
            if (Number.isNaN(parsed)) return;
            setParsed((prev) => ({
              ...prev,
              state: { ...prev.state, timestampUtc: new Date(parsed).toISOString() },
            }));
          }}
        />

        <label htmlFor="time-slider" style={{ display: "block", marginTop: 8, marginBottom: 4 }}>
          Time of day (solar day starting {fmtDate(dayWindow.start)} {fmtTime(dayWindow.start)} UTC)
        </label>
        <input
          id="time-slider"
          data-testid="time-slider"
          type="range"
          min={dayWindow.start}
          max={dayWindow.end}
          step={sliderStepMs}
          value={Math.min(dayWindow.end, Math.max(dayWindow.start, timestampMs))}
          style={{ width: "100%", minHeight: 44 }}
          aria-valuetext={new Date(timestampMs).toISOString()}
          onChange={(e) => {
            const ms = Number(e.target.value);
            if (!Number.isFinite(ms)) return;
            setParsed((prev) => ({
              ...prev,
              state: { ...prev.state, timestampUtc: new Date(ms).toISOString() },
            }));
          }}
        />

        <div data-testid="sun" style={{ marginTop: 6, color: "#555" }}>
          Sun: azimuth {sun.azimuthDeg.toFixed(2)}° · altitude {sun.altitudeDeg.toFixed(2)}°
          {sun.altitudeDeg <= 0 && " (below horizon — no shadows shown)"}
        </div>

        {paramErrors.length > 0 && (
          <ul data-testid="param-errors" style={{ margin: "8px 0 0", paddingLeft: 18, color: "#a00" }}>
            {paramErrors.map((e) => (
              <li key={e}>{e}</li>
            ))}
          </ul>
        )}

        <hr style={{ margin: "10px 0" }} />

        {state.scene === null && (
          <button
            type="button"
            data-testid="load-data"
            onClick={() => void handleLoadDataHere()}
            disabled={sceneLoading}
            style={{ minHeight: 44, minWidth: 44, padding: "6px 12px" }}
          >
            {sceneLoading ? "Loading…" : "Load data here"}
          </button>
        )}
        {state.scene !== null && (
          <div style={{ color: "#555" }}>
            Verify scene: <strong>{state.scene}</strong> — {verifyScene(state.scene)?.description}
          </div>
        )}
        {sceneLoadError !== null && (
          <div role="alert" style={{ color: "#a00", marginTop: 6 }}>
            Data load failed: {sceneLoadError}
          </div>
        )}
        {shadowFailure !== null && (
          <div role="alert" style={{ color: "#a00", marginTop: 6 }}>
            Shadow computation failed: {shadowFailure}
          </div>
        )}
        {shadowLimitations.length > 0 && (
          <ul style={{ margin: "6px 0 0", paddingLeft: 18, color: "#a00" }}>
            {shadowLimitations.map((f, i) => (
              <li key={i}>{failureText(f)}</li>
            ))}
          </ul>
        )}

        {loadedScene !== null && (
          <div style={{ marginTop: 8 }}>
            <div>
              Buildings: {loadedScene.buildingCount} · Vegetation: {loadedScene.vegetationCount}
            </div>
            <div style={{ marginTop: 2 }}>
              Height confidence legend:
              <ul style={{ margin: "2px 0 0", paddingLeft: 0, listStyle: "none" }}>
                {(Object.keys(HEIGHT_QUALITY_LABELS) as HeightQuality[]).map((q) => (
                  <li key={q} style={{ display: "flex", alignItems: "center", gap: 6, marginTop: 2 }}>
                    <span
                      aria-hidden="true"
                      style={{
                        display: "inline-block",
                        width: 12,
                        height: 12,
                        background: HEIGHT_QUALITY_COLORS[q],
                        border: "1px solid #0003",
                      }}
                    />
                    {HEIGHT_QUALITY_LABELS[q]}: {loadedScene.heightQuality[q]}
                  </li>
                ))}
              </ul>
            </div>
            <div style={{ marginTop: 6 }}>
              {loadedScene.sources.map((s) => (
                <div key={s.kind}>
                  {s.kind}: {s.label} — {s.status}
                  {s.detail !== undefined && ` (${s.detail})`}
                </div>
              ))}
            </div>
            {shadowSkipped !== null && shadowSkipped.total > 0 && (
              <div style={{ marginTop: 4, color: "#555" }}>
                {shadowSkipped.total} shadow piece(s) not drawn (
                {shadowSkipped.sunBelowMinAltitude > 0 && `${shadowSkipped.sunBelowMinAltitude} sun too low`}
                {shadowSkipped.sunBelowMinAltitude > 0 && shadowSkipped.atOrBelowPlane > 0 && ", "}
                {shadowSkipped.atOrBelowPlane > 0 && `${shadowSkipped.atOrBelowPlane} obstacle at/below ground`}
                )
              </div>
            )}
            {loadedScene.failures.length > 0 && (
              <ul style={{ margin: "6px 0 0", paddingLeft: 18, color: "#a00" }}>
                {loadedScene.failures.map((f, i) => (
                  <li key={i}>{failureText(f)}</li>
                ))}
              </ul>
            )}

            {/* Deliverable 3: provider diagnostics. Never a pass/fail gate — counts only. */}
            <div data-testid="provider-diagnostics" style={{ marginTop: 6, color: "#555" }}>
              Candidates: {loadedScene.metrics.candidateCount} · dedup matches: {loadedScene.metrics.dedupMatches} (
              {loadedScene.metrics.crossReferenceMatches} cross-ref, {loadedScene.metrics.geometryMatches} geometry) ·
              conflicts: {loadedScene.conflictCount}
              <div>
                Height method:{" "}
                {Object.entries(loadedScene.metrics.heightByMethod)
                  .filter(([, n]) => n > 0)
                  .map(([m, n]) => `${m}: ${n}`)
                  .join(", ") || "none"}
              </div>
              {Object.keys(loadedScene.rejectedByProvider).length > 0 && (
                <div>
                  Rejected malformed features:{" "}
                  {Object.entries(loadedScene.rejectedByProvider)
                    .map(([p, n]) => `${p}: ${n}`)
                    .join(", ")}
                </div>
              )}
            </div>

            {/* Deliverable 1 (terrain) */}
            {loadedScene.terrainRef !== undefined && (
              <div data-testid="terrain-provenance" style={{ marginTop: 6, color: "#555" }}>
                Terrain: {loadedScene.terrainRef.provider} / {loadedScene.terrainRef.datasetId} — model{" "}
                <strong>{loadedScene.terrainRef.model}</strong>, {loadedScene.terrainRef.resolutionMetres} m
                resolution
                {loadedScene.terrainRef.verticalDatum !== undefined &&
                  `, vertical datum ${loadedScene.terrainRef.verticalDatum}`}
                {loadedScene.terrainRef.version !== undefined && `, version ${loadedScene.terrainRef.version}`}
                {loadedScene.terrainQuality !== undefined && (
                  <div>
                    Terrain quality: {levelText(loadedScene.terrainQuality.level)}
                    {loadedScene.terrainQuality.assumptions.length > 0 && (
                      <ul style={{ margin: "2px 0 0", paddingLeft: 18 }}>
                        {loadedScene.terrainQuality.assumptions.map((a, i) => (
                          <li key={i}>{a}</li>
                        ))}
                      </ul>
                    )}
                  </div>
                )}
              </div>
            )}

            {/* Deliverable 1 (vegetation): no map layer renders vegetation yet, so this list
                is the only place its provenance is visible. */}
            {loadedScene.scene.vegetation.length > 0 && (
              <div data-testid="vegetation-quality" style={{ marginTop: 6, color: "#555" }}>
                Vegetation:
                <ul style={{ margin: "2px 0 0", paddingLeft: 18 }}>
                  {loadedScene.scene.vegetation.map((v) => (
                    <li key={v.id}>
                      {v.id} — {v.source.provider}
                      {v.kind !== undefined && ` (${v.kind})`}
                      {v.quality !== undefined && (
                        <>
                          : geometry {levelText(v.quality.geometry.level)}, height{" "}
                          {levelText(v.quality.height.level)}, transmission {levelText(v.quality.transmission.level)}
                          {v.quality.transmission.assumptions.length > 0 &&
                            ` — ${v.quality.transmission.assumptions.join("; ")}`}
                        </>
                      )}
                    </li>
                  ))}
                </ul>
              </div>
            )}

            {/* Deliverable 2: quality overlay toggle + legend. Off by default, rendering only. */}
            <div style={{ marginTop: 6 }}>
              <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
                <input
                  type="checkbox"
                  data-testid="quality-overlay-toggle"
                  checked={qualityOverlayOn}
                  onChange={(e) => setQualityOverlayOn(e.target.checked)}
                  style={{ minHeight: 20, minWidth: 20 }}
                />
                Quality overlay (footprint fill + text label; colour is not the only cue)
              </label>
              {qualityOverlayOn && (
                <ul data-testid="quality-legend" style={{ margin: "4px 0 0", paddingLeft: 0, listStyle: "none" }}>
                  {(Object.keys(QUALITY_CLASS_WORDS) as QualityClass[]).map((c) => (
                    <li key={c} style={{ display: "flex", alignItems: "center", gap: 6, marginTop: 2 }}>
                      <span
                        aria-hidden="true"
                        style={{
                          display: "inline-block",
                          width: 16,
                          height: 16,
                          background: QUALITY_CLASS_COLORS[c],
                          border: "1px solid #0003",
                          textAlign: "center",
                          font: "bold 11px system-ui, sans-serif",
                          lineHeight: "16px",
                        }}
                      >
                        {QUALITY_CLASS_LABEL[c]}
                      </span>
                      {QUALITY_CLASS_WORDS[c]}
                    </li>
                  ))}
                </ul>
              )}
            </div>

            {/* Deliverable 1 (building): pick a building, then its quality/provenance below. */}
            {loadedScene.scene.buildings.length > 0 && (
              <div style={{ marginTop: 6 }}>
                Buildings (click to inspect):
                <div style={{ display: "flex", flexWrap: "wrap", gap: 4, marginTop: 2 }}>
                  {loadedScene.scene.buildings.map((b) => (
                    <button
                      key={b.id}
                      type="button"
                      data-testid={`building-row-${b.id}`}
                      onClick={() => setSelectedBuildingId(b.id)}
                      aria-pressed={selectedBuildingId === b.id}
                      style={{
                        minHeight: 28,
                        padding: "2px 8px",
                        fontWeight: selectedBuildingId === b.id ? 700 : 400,
                        border: selectedBuildingId === b.id ? "2px solid #333" : "1px solid #999",
                      }}
                    >
                      {b.id}
                    </button>
                  ))}
                </div>
              </div>
            )}
            {(() => {
              const b = loadedScene.scene.buildings.find((x) => x.id === selectedBuildingId);
              if (b === undefined) return null;
              const height = b.roofHeight - b.baseHeight;
              return (
                <div
                  data-testid="quality-inspector"
                  style={{ marginTop: 6, padding: 6, border: "1px solid #ccc", borderRadius: 4 }}
                >
                  <div style={{ fontWeight: 600 }}>Quality/provenance: {b.id}</div>
                  <div>
                    Provider: {sourceRefText(b.source)}
                    {(b.mergedFrom?.length ?? 0) > 1 &&
                      ` — merged from ${b.mergedFrom!.map(sourceRefText).join(", ")}`}
                  </div>
                  <div>Footprint quality: {b.quality === undefined ? "unknown" : levelText(b.quality.footprint.level)}</div>
                  <div>
                    Height: {height} m — method {b.heightMethod ?? "unknown"}, quality{" "}
                    {b.quality === undefined ? "unknown" : levelText(b.quality.height.level)}
                    {b.quality !== undefined && b.quality.height.assumptions.length > 0 && (
                      <ul style={{ margin: "2px 0 0", paddingLeft: 18 }}>
                        {b.quality.height.assumptions.map((a, i) => (
                          <li key={i}>{a}</li>
                        ))}
                      </ul>
                    )}
                  </div>
                  {b.roof !== undefined && (
                    <div>
                      Roof: {b.roof.shape}
                      {b.roof.ridgeHeight !== undefined && `, ridge ${b.roof.ridgeHeight} m`}, quality{" "}
                      {levelText(b.roof.quality.level)}
                    </div>
                  )}
                  {b.roof?.ridgeHeight !== undefined && b.roof.ridgeHeight > b.roofHeight && (
                    <div data-testid="roof-flat-prism-limitation" style={{ marginTop: 2, color: "#a00" }}>
                      Shadows use the flat prism top ({b.roofHeight} m), not the ridge ({b.roof.ridgeHeight} m): the CPU
                      engine extrudes flat prisms, so a pitched roof's ridge is metadata only.
                    </div>
                  )}
                  {(b.conflicts?.length ?? 0) > 0 && (
                    <div role="alert" data-testid="quality-conflict-warning" style={{ marginTop: 4, color: "#a00" }}>
                      Provider conflict:
                      <ul style={{ margin: "2px 0 0", paddingLeft: 18 }}>
                        {b.conflicts!.map((c, i) => (
                          <li key={i}>
                            {c.field}: kept {sourceRefText(c.selected)} over{" "}
                            {c.alternatives.map((a) => sourceRefText(a.source)).join(", ")} — {c.reason}
                          </li>
                        ))}
                      </ul>
                    </div>
                  )}
                </div>
              );
            })()}
          </div>
        )}

        <hr style={{ margin: "10px 0" }} />

        <fieldset style={{ border: "none", padding: 0, margin: 0 }}>
          <legend style={{ padding: 0, marginBottom: 4 }}>Observation point (keyboard-settable)</legend>
          <label htmlFor="obs-lat" style={{ display: "inline-block", width: 70 }}>
            Latitude
          </label>
          <input
            id="obs-lat"
            data-testid="obs-lat"
            type="number"
            step="0.000001"
            value={latInput}
            style={{ minHeight: 44, width: 120 }}
            onChange={(e) => setLatInput(e.target.value)}
          />
          <br />
          <label htmlFor="obs-lon" style={{ display: "inline-block", width: 70 }}>
            Longitude
          </label>
          <input
            id="obs-lon"
            data-testid="obs-lon"
            type="number"
            step="0.000001"
            value={lonInput}
            style={{ minHeight: 44, width: 120 }}
            onChange={(e) => setLonInput(e.target.value)}
          />
          <br />
          <button
            type="button"
            data-testid="set-point"
            onClick={handleSetPoint}
            style={{ minHeight: 44, minWidth: 44, marginTop: 6, padding: "6px 12px" }}
          >
            Set point
          </button>
        </fieldset>
        <div style={{ color: "#777", marginTop: 2 }}>Or click the map to set the point.</div>

        <hr style={{ margin: "10px 0" }} />

        <div data-testid="analysis-panel" role="status" aria-live="polite">
          {observationPoint === null && <div>No observation point set.</div>}
          {observationPoint !== null && loadedScene === null && (
            <div>Observation point set. Load data (or pick a `?scene=` verify scene) to analyse it.</div>
          )}
          {analysisError !== null && (
            <div role="alert" style={{ color: "#a00" }}>
              Analysis failed: {analysisError}
            </div>
          )}
          {analysis !== null && (
            <div>
              <div style={{ fontWeight: 600 }}>
                {analysis.exposure.sunnyNow ? "☀️ Sunny now" : "☁️ Shaded now"}
              </div>
              <div>
                Blocking: {occlusionText(analysis.visibility.occlusion, loadedScene)}
              </div>
              <div>Today's total direct sun: {analysis.exposure.directSunHours.toFixed(2)} h</div>
              <div>
                Sunny intervals today:{" "}
                {analysis.exposure.sunnyIntervals.length === 0
                  ? "none"
                  : analysis.exposure.sunnyIntervals
                      .map(
                        (iv) =>
                          `${fmtBound(iv.start, analysis.exposure.window.start)}–${fmtBound(iv.end, analysis.exposure.window.start)}`,
                      )
                      .join(", ")}
              </div>
              {analysis.exposure.nextSunTransition !== null && (
                <div>Next sun: {fmtBound(analysis.exposure.nextSunTransition, analysis.exposure.window.start)}</div>
              )}
              {analysis.exposure.nextShadeTransition !== null && (
                <div>Next shade: {fmtBound(analysis.exposure.nextShadeTransition, analysis.exposure.window.start)}</div>
              )}
              <div>Sampling interval: {analysis.exposure.intervalMinutes} min</div>
              <div>Observer height: {analysis.observerHeightMetres} m</div>
              {analysis.failures.length > 0 && (
                <ul style={{ margin: "6px 0 0", paddingLeft: 18, color: "#a00" }}>
                  {analysis.failures.map((f, i) => (
                    <li key={i}>{failureText(f)}</li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </div>
      </div>
    </>
  );
}

function occlusionText(
  occlusion: PointAnalysis["visibility"]["occlusion"],
  loadedScene: LoadedScene | null,
): string {
  switch (occlusion.kind) {
    case "clear":
      return "nothing (clear line to the sun)";
    case "sun-below-horizon":
      return "sun is below the horizon";
    case "terrain":
      return `terrain (horizon altitude ${(occlusion.horizonAltitudeRad * RAD_TO_DEG).toFixed(1)}°)`;
    case "building": {
      const b = loadedScene?.scene.buildings.find((x) => x.id === occlusion.obstacleId);
      const quality = b === undefined ? "" : ` (height confidence: ${HEIGHT_QUALITY_LABELS[b.heightQuality]})`;
      return `building ${occlusion.obstacleId}${quality}`;
    }
    case "vegetation":
      return `vegetation ${occlusion.obstacleIds.join(", ")}`;
  }
}
