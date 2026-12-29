//! `load_scene` and `import_provider_json`: compose OSM, Overture, CityJSON, and DEM providers
//! into a conflated `LoadedScene` with per-provider provenance, metrics, and failure rollup.

use crate::clock::Clock;
use crate::conflate::{ConflateMetrics, ConflateOptions, conflate_buildings};
use crate::geo::AnalysisBBox;
use opensun_data_model::{
    BuildingCandidate, DataQualityResult, Failure, Footprint, OpenSunResult, Scene, SceneOrigin,
    TerrainRef, VegetationObstacle,
};
use opensun_provider_cityjson::{CityJsonParseOptions, parse_cityjson};
use opensun_provider_osm::{
    DEFAULT_ENDPOINT, OsmParseOptions, OverpassBBox, OverpassTransport, fetch_overpass,
    parse_overpass_candidates,
};
use opensun_provider_overture::{OvertureParseOptions, parse_overture_buildings};
use opensun_shadow_cpu::TerrainInput;
use opensun_terrain::{
    DemBBox, DemSource, DemTileTransport, LoadElevationGridOptions,
    load_elevation_grid_with_fallback, terrarium_source,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const DEFAULT_DEM_ZOOM: u32 = 14;
pub const BUILDINGS_LABEL: &str = "OpenStreetMap via Overpass";
pub const BUILDINGS_LICENCE: &str = "ODbL 1.0 — © OpenStreetMap contributors";
pub const OVERTURE_LABEL: &str = "Overture Maps buildings";
pub const OVERTURE_URL: &str = "https://docs.overturemaps.org/schema/reference/buildings/building/";
pub const OVERTURE_LICENCE: &str =
    "ODbL 1.0 — Overture Maps Foundation, overturemaps.org; © OpenStreetMap contributors";
pub const CITYJSON_LABEL: &str = "CityJSON / LoD2 document";
pub const CITYJSON_URL: &str = "https://www.cityjson.org/specs/";
pub const CITYJSON_LICENCE: &str = "Per-dataset: see the document's own metadata";
/// Maximum raw JSON payload accepted by [`import_provider_json`] (`64 MiB`), matching the browser file-import cap.
pub const MAX_IMPORT_JSON_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    Buildings,
    Terrain,
    Basemap,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Buildings => "buildings",
            Self::Terrain => "terrain",
            Self::Basemap => "basemap",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceStatus {
    Loaded,
    Failed,
    Absent,
}

impl SourceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Loaded => "loaded",
            Self::Failed => "failed",
            Self::Absent => "absent",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub kind: SourceKind,
    pub label: String,
    pub url: String,
    pub licence: String,
    pub status: SourceStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneTimingsMs {
    pub buildings: f64,
    pub terrain: f64,
    pub total: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedScene {
    pub scene: Scene,
    #[serde(skip)]
    pub candidates: Vec<BuildingCandidate>,
    #[serde(skip)]
    pub terrain: Option<TerrainInput>,
    pub building_count: usize,
    pub vegetation_count: usize,
    pub height_quality: BTreeMap<String, usize>,
    pub sources: Vec<SourceInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terrain_ref: Option<TerrainRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terrain_quality: Option<DataQualityResult>,
    pub metrics: ConflateMetrics,
    pub conflict_count: usize,
    pub rejected_by_provider: BTreeMap<String, usize>,
    pub failures: Vec<Failure>,
    pub timings_ms: SceneTimingsMs,
}

pub fn zero_height_quality_counts() -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for hq in opensun_data_model::HeightQuality::ALL {
        m.insert(hq.as_str().to_string(), 0);
    }
    m
}

pub struct SceneLoadOptions<'a> {
    pub bbox: AnalysisBBox,
    pub dem_zoom: Option<u32>,
    pub overpass_endpoint: Option<&'a str>,
    pub timeout_ms: Option<u64>,
    pub overture_buildings: Option<&'a Value>,
    pub cityjson_document: Option<&'a Value>,
    pub dem_sources: Option<&'a [DemSource]>,
    pub conflate: ConflateOptions,
}

impl<'a> SceneLoadOptions<'a> {
    pub fn new(bbox: AnalysisBBox) -> Self {
        Self {
            bbox,
            dem_zoom: None,
            overpass_endpoint: None,
            timeout_ms: None,
            overture_buildings: None,
            cityjson_document: None,
            dem_sources: None,
            conflate: ConflateOptions::default(),
        }
    }
}

fn bbox_error(b: &AnalysisBBox) -> Option<String> {
    for (k, v) in [
        ("south", b.south),
        ("west", b.west),
        ("north", b.north),
        ("east", b.east),
    ] {
        if !v.is_finite() {
            return Some(format!("bbox.{k} is not finite"));
        }
    }
    if b.south < -90.0 || b.north > 90.0 || b.south >= b.north {
        return Some("bbox latitudes out of order or range".to_string());
    }
    if b.west < -180.0 || b.east > 180.0 || b.west >= b.east {
        return Some("bbox longitudes out of order or range".to_string());
    }
    None
}

struct CandidateHalf {
    provider: &'static str,
    candidates: Vec<BuildingCandidate>,
    vegetation: Vec<VegetationObstacle>,
    sources: Vec<SourceInfo>,
    failures: Vec<Failure>,
}

async fn load_osm<T: OverpassTransport + ?Sized>(
    opts: &SceneLoadOptions<'_>,
    transport: &T,
) -> CandidateHalf {
    let endpoint = opts.overpass_endpoint.unwrap_or(DEFAULT_ENDPOINT);
    let make_info = |status: SourceStatus, detail: Option<String>| SourceInfo {
        kind: SourceKind::Buildings,
        label: BUILDINGS_LABEL.to_string(),
        url: endpoint.to_string(),
        licence: BUILDINGS_LICENCE.to_string(),
        status,
        detail,
        provider_id: Some("osm".to_string()),
    };

    let obbox = OverpassBBox {
        south: opts.bbox.south,
        west: opts.bbox.west,
        north: opts.bbox.north,
        east: opts.bbox.east,
    };
    let raw = match fetch_overpass(transport, &obbox, Some(endpoint), opts.timeout_ms).await {
        Ok(val) => val,
        Err(f) => {
            let detail = Some(f.detail().to_string());
            return CandidateHalf {
                provider: "osm",
                candidates: Vec::new(),
                vegetation: Vec::new(),
                sources: vec![make_info(SourceStatus::Failed, detail)],
                failures: vec![f],
            };
        }
    };
    match parse_overpass_candidates(&raw, &OsmParseOptions::default()) {
        Ok(parsed) => CandidateHalf {
            provider: "osm",
            candidates: parsed.candidates,
            vegetation: parsed.vegetation,
            sources: vec![make_info(SourceStatus::Loaded, None)],
            failures: parsed.failures,
        },
        Err(f) => {
            let detail = Some(f.detail().to_string());
            CandidateHalf {
                provider: "osm",
                candidates: Vec::new(),
                vegetation: Vec::new(),
                sources: vec![make_info(SourceStatus::Failed, detail)],
                failures: vec![f],
            }
        }
    }
}

fn load_overture_half(raw: Option<&Value>) -> CandidateHalf {
    let Some(val) = raw else {
        return CandidateHalf {
            provider: "overture",
            candidates: Vec::new(),
            vegetation: Vec::new(),
            sources: Vec::new(),
            failures: Vec::new(),
        };
    };
    match parse_overture_buildings(val, &OvertureParseOptions::default()) {
        Ok(parsed) => CandidateHalf {
            provider: "overture",
            candidates: parsed.candidates,
            vegetation: Vec::new(),
            sources: vec![SourceInfo {
                kind: SourceKind::Buildings,
                label: OVERTURE_LABEL.to_string(),
                url: OVERTURE_URL.to_string(),
                licence: OVERTURE_LICENCE.to_string(),
                status: SourceStatus::Loaded,
                detail: None,
                provider_id: Some("overture".to_string()),
            }],
            failures: parsed.failures,
        },
        Err(f) => {
            let detail = Some(f.detail().to_string());
            CandidateHalf {
                provider: "overture",
                candidates: Vec::new(),
                vegetation: Vec::new(),
                sources: vec![SourceInfo {
                    kind: SourceKind::Buildings,
                    label: OVERTURE_LABEL.to_string(),
                    url: OVERTURE_URL.to_string(),
                    licence: OVERTURE_LICENCE.to_string(),
                    status: SourceStatus::Failed,
                    detail,
                    provider_id: Some("overture".to_string()),
                }],
                failures: vec![f],
            }
        }
    }
}

fn cityjson_dataset_licence(val: &Value) -> String {
    let title = val
        .get("metadata")
        .and_then(Value::as_object)
        .and_then(|m| m.get("datasetTitle").or_else(|| m.get("identifier")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match title {
        Some(t) => format!("CityJSON dataset: {t} (per-dataset terms)"),
        None => CITYJSON_LICENCE.to_string(),
    }
}

fn load_cityjson_half(raw: Option<&Value>) -> CandidateHalf {
    let Some(val) = raw else {
        return CandidateHalf {
            provider: "cityjson",
            candidates: Vec::new(),
            vegetation: Vec::new(),
            sources: Vec::new(),
            failures: Vec::new(),
        };
    };
    let licence = cityjson_dataset_licence(val);
    match parse_cityjson(val, &CityJsonParseOptions::default()) {
        Ok(parsed) => CandidateHalf {
            provider: "cityjson",
            candidates: parsed.candidates,
            vegetation: Vec::new(),
            sources: vec![SourceInfo {
                kind: SourceKind::Buildings,
                label: CITYJSON_LABEL.to_string(),
                url: CITYJSON_URL.to_string(),
                licence,
                status: SourceStatus::Loaded,
                detail: None,
                provider_id: Some("cityjson".to_string()),
            }],
            failures: parsed.failures,
        },
        Err(f) => {
            let detail = Some(f.detail().to_string());
            CandidateHalf {
                provider: "cityjson",
                candidates: Vec::new(),
                vegetation: Vec::new(),
                sources: vec![SourceInfo {
                    kind: SourceKind::Buildings,
                    label: CITYJSON_LABEL.to_string(),
                    url: CITYJSON_URL.to_string(),
                    licence,
                    status: SourceStatus::Failed,
                    detail,
                    provider_id: Some("cityjson".to_string()),
                }],
                failures: vec![f],
            }
        }
    }
}

struct TerrainHalf {
    provider_id: String,
    terrain: Option<TerrainInput>,
    terrain_ref: Option<TerrainRef>,
    quality: Option<DataQualityResult>,
    source: SourceInfo,
    failures: Vec<Failure>,
}

async fn load_terrain_half<D: DemTileTransport + ?Sized>(
    opts: &SceneLoadOptions<'_>,
    dem_transport: Option<&D>,
) -> TerrainHalf {
    let default_sources = [terrarium_source()];
    let sources = opts.dem_sources.unwrap_or(&default_sources);
    let primary = sources.first().cloned().unwrap_or_else(terrarium_source);

    let Some(transport) = dem_transport else {
        return TerrainHalf {
            provider_id: primary.id.clone(),
            terrain: None,
            terrain_ref: None,
            quality: None,
            source: SourceInfo {
                kind: SourceKind::Terrain,
                label: primary.label.clone(),
                url: primary.url_template.clone(),
                licence: format!("Mixed per source tile; see {}", primary.attribution_url),
                status: SourceStatus::Absent,
                detail: Some("no image decoder supplied: DEM not requested".to_string()),
                provider_id: Some(primary.id),
            },
            failures: Vec::new(),
        };
    };

    let mut dem_opts = LoadElevationGridOptions::new(
        DemBBox {
            south: opts.bbox.south,
            west: opts.bbox.west,
            north: opts.bbox.north,
            east: opts.bbox.east,
        },
        opts.dem_zoom.unwrap_or(DEFAULT_DEM_ZOOM),
    );
    if let Some(t) = opts.timeout_ms {
        dem_opts.timeout_ms = t;
    }

    match load_elevation_grid_with_fallback(sources, &dem_opts, transport).await {
        Ok(loaded) => {
            let used = &loaded.source;
            let partial = loaded.loaded_tiles < loaded.requested_tiles;
            let fell_back = used.id != primary.id;
            let mut details = Vec::new();
            if fell_back {
                details.push(format!("fell back to {}", used.label));
            }
            if partial {
                details.push(format!(
                    "{}/{} tiles loaded",
                    loaded.loaded_tiles, loaded.requested_tiles
                ));
            }
            TerrainHalf {
                provider_id: used.id.clone(),
                terrain: Some(TerrainInput {
                    grid: loaded.grid,
                    step_metres: None,
                    max_distance_metres: None,
                }),
                terrain_ref: Some(loaded.terrain_ref),
                quality: Some(loaded.quality),
                source: SourceInfo {
                    kind: SourceKind::Terrain,
                    label: used.label.clone(),
                    url: used.url_template.clone(),
                    licence: format!("Mixed per source tile; see {}", used.attribution_url),
                    status: SourceStatus::Loaded,
                    detail: if details.is_empty() {
                        None
                    } else {
                        Some(details.join("; "))
                    },
                    provider_id: Some(used.id.clone()),
                },
                failures: loaded.failures,
            }
        }
        Err(f) => {
            let detail = Some(f.detail().to_string());
            TerrainHalf {
                provider_id: primary.id.clone(),
                terrain: None,
                terrain_ref: None,
                quality: None,
                source: SourceInfo {
                    kind: SourceKind::Terrain,
                    label: primary.label,
                    url: primary.url_template,
                    licence: format!("Mixed per source tile; see {}", primary.attribution_url),
                    status: SourceStatus::Failed,
                    detail,
                    provider_id: Some(primary.id),
                },
                failures: vec![f],
            }
        }
    }
}

fn count_malformed(failures: &[Failure]) -> usize {
    failures
        .iter()
        .filter(|f| matches!(f, Failure::MalformedInput { .. }))
        .count()
}

pub async fn load_scene<O, D>(
    opts: &SceneLoadOptions<'_>,
    overpass: &O,
    dem_transport: Option<&D>,
    clock: &dyn Clock,
) -> OpenSunResult<LoadedScene>
where
    O: OverpassTransport + ?Sized,
    D: DemTileTransport + ?Sized,
{
    if let Some(err) = bbox_error(&opts.bbox) {
        return Err(Failure::malformed(err));
    }

    let t0 = clock.now_ms();
    let tb0 = clock.now_ms();
    let osm_half = load_osm(opts, overpass).await;
    let overture_half = load_overture_half(opts.overture_buildings);
    let cityjson_half = load_cityjson_half(opts.cityjson_document);
    let buildings_ms = (clock.now_ms() - tb0).max(0.0);

    let tt0 = clock.now_ms();
    let terrain_half = load_terrain_half(opts, dem_transport).await;
    let terrain_ms = (clock.now_ms() - tt0).max(0.0);

    let halves = [osm_half, overture_half, cityjson_half];
    let mut candidates = Vec::new();
    let mut vegetation = Vec::new();
    let mut sources = Vec::new();
    let mut failures = Vec::new();
    let mut rejected_by_provider = BTreeMap::new();

    for h in halves {
        let rej = count_malformed(&h.failures);
        if rej > 0 {
            rejected_by_provider.insert(h.provider.to_string(), rej);
        }
        candidates.extend(h.candidates);
        vegetation.extend(h.vegetation);
        sources.extend(h.sources);
        failures.extend(h.failures);
    }

    let terrain_rej = count_malformed(&terrain_half.failures);
    if terrain_rej > 0 {
        rejected_by_provider.insert(terrain_half.provider_id.clone(), terrain_rej);
    }
    sources.push(terrain_half.source);
    failures.extend(terrain_half.failures);

    let origin = SceneOrigin {
        lon: (opts.bbox.west + opts.bbox.east) / 2.0,
        lat: (opts.bbox.south + opts.bbox.north) / 2.0,
    };
    let conflated = conflate_buildings(origin, &candidates, &opts.conflate);

    let mut height_quality = zero_height_quality_counts();
    for b in &conflated.buildings {
        *height_quality
            .entry(b.height_quality.as_str().to_string())
            .or_insert(0) += 1;
    }

    let scene = Scene {
        origin,
        buildings: conflated.buildings,
        vegetation,
        terrain: terrain_half.terrain_ref.clone(),
    };
    let building_count = scene.buildings.len();
    let vegetation_count = scene.vegetation.len();
    let conflict_count = conflated.metrics.conflicts;

    Ok(LoadedScene {
        scene,
        candidates,
        terrain: terrain_half.terrain,
        building_count,
        vegetation_count,
        height_quality,
        sources,
        terrain_ref: terrain_half.terrain_ref,
        terrain_quality: terrain_half.quality,
        metrics: conflated.metrics,
        conflict_count,
        rejected_by_provider,
        failures,
        timings_ms: SceneTimingsMs {
            buildings: buildings_ms,
            terrain: terrain_ms,
            total: (clock.now_ms() - t0).max(0.0),
        },
    })
}

fn infer_origin_from_candidates(
    candidates: &[BuildingCandidate],
    fallback: SceneOrigin,
) -> SceneOrigin {
    let Some(first) = candidates.first() else {
        return fallback;
    };
    let ring = match &first.footprint {
        Footprint::Polygon(rings) => rings.first(),
        Footprint::MultiPolygon(polys) => polys.first().and_then(|r| r.first()),
    };
    let Some(pts) = ring.filter(|r| r.len() > 1) else {
        return fallback;
    };
    let n = pts.len() - 1;
    let mut sum_lon = 0.0;
    let mut sum_lat = 0.0;
    for p in &pts[..n] {
        sum_lon += p[0];
        sum_lat += p[1];
    }
    SceneOrigin {
        lon: sum_lon / (n as f64),
        lat: sum_lat / (n as f64),
    }
}

/// Import boundary: parses a user-supplied CityJSON, Overture GeoJSON/rows, or Overpass JSON
/// document and either creates a standalone `LoadedScene` or merges/conflates into `existing`.
pub fn import_provider_json(
    raw_json_text: &str,
    fallback_origin: SceneOrigin,
    existing: Option<&LoadedScene>,
    clock: &dyn Clock,
) -> OpenSunResult<LoadedScene> {
    if raw_json_text.len() > MAX_IMPORT_JSON_BYTES {
        return Err(Failure::malformed(format!(
            "JSON document size ({:.1} MiB) exceeds 64 MiB import limit",
            (raw_json_text.len() as f64) / (1024.0 * 1024.0)
        )));
    }
    let t0 = clock.now_ms();
    let val: Value = serde_json::from_str(raw_json_text)
        .map_err(|e| Failure::malformed(format!("invalid JSON document: {e}")))?;

    let half = if val.get("type").and_then(Value::as_str) == Some("CityJSON") {
        let parsed = parse_cityjson(&val, &CityJsonParseOptions::default())?;
        CandidateHalf {
            provider: "cityjson",
            candidates: parsed.candidates,
            vegetation: Vec::new(),
            sources: vec![SourceInfo {
                kind: SourceKind::Buildings,
                label: CITYJSON_LABEL.to_string(),
                url: CITYJSON_URL.to_string(),
                licence: cityjson_dataset_licence(&val),
                status: SourceStatus::Loaded,
                detail: Some("user-imported file".to_string()),
                provider_id: Some("cityjson".to_string()),
            }],
            failures: parsed.failures,
        }
    } else if val.is_array() || val.get("type").and_then(Value::as_str) == Some("FeatureCollection")
    {
        let parsed = parse_overture_buildings(&val, &OvertureParseOptions::default())?;
        CandidateHalf {
            provider: "overture",
            candidates: parsed.candidates,
            vegetation: Vec::new(),
            sources: vec![SourceInfo {
                kind: SourceKind::Buildings,
                label: OVERTURE_LABEL.to_string(),
                url: OVERTURE_URL.to_string(),
                licence: OVERTURE_LICENCE.to_string(),
                status: SourceStatus::Loaded,
                detail: Some("user-imported file".to_string()),
                provider_id: Some("overture".to_string()),
            }],
            failures: parsed.failures,
        }
    } else if val.get("elements").and_then(Value::as_array).is_some() {
        let parsed = parse_overpass_candidates(&val, &OsmParseOptions::default())?;
        CandidateHalf {
            provider: "osm",
            candidates: parsed.candidates,
            vegetation: parsed.vegetation,
            sources: vec![SourceInfo {
                kind: SourceKind::Buildings,
                label: "OpenStreetMap (imported JSON)".to_string(),
                url: "local-import".to_string(),
                licence: BUILDINGS_LICENCE.to_string(),
                status: SourceStatus::Loaded,
                detail: Some("user-imported file".to_string()),
                provider_id: Some("osm".to_string()),
            }],
            failures: parsed.failures,
        }
    } else {
        return Err(Failure::malformed(
            "unrecognised building file: expected CityJSON, Overture GeoJSON FeatureCollection/rows, or Overpass JSON",
        ));
    };

    let origin = match existing {
        Some(prev) => prev.scene.origin,
        None => infer_origin_from_candidates(&half.candidates, fallback_origin),
    };

    let mut all_candidates = Vec::new();
    let mut vegetation = half.vegetation;
    let mut sources = Vec::new();
    let mut failures = half.failures.clone();
    let mut rejected_by_provider = BTreeMap::new();

    let rej = count_malformed(&half.failures);
    if rej > 0 {
        rejected_by_provider.insert(half.provider.to_string(), rej);
    }

    if let Some(prev) = existing {
        for c in &prev.candidates {
            if c.source.provider != half.provider {
                all_candidates.push(c.clone());
            }
        }
        if half.provider != "osm" {
            vegetation.extend(prev.scene.vegetation.clone());
        }
        for s in &prev.sources {
            if s.provider_id.as_deref() != Some(half.provider) && s.status != SourceStatus::Absent {
                sources.push(s.clone());
            }
        }
        for (k, v) in &prev.rejected_by_provider {
            if k != half.provider {
                rejected_by_provider.insert(k.clone(), *v);
            }
        }
    }
    all_candidates.extend(half.candidates);
    sources.extend(half.sources);

    let has_terrain_source = sources.iter().any(|s| s.kind == SourceKind::Terrain);
    if !has_terrain_source {
        sources.push(SourceInfo {
            kind: SourceKind::Terrain,
            label: "No DEM loaded (imported scene)".to_string(),
            url: "n/a".to_string(),
            licence: "n/a".to_string(),
            status: SourceStatus::Absent,
            detail: Some("flat ground datum assumed until DEM is loaded".to_string()),
            provider_id: None,
        });
    }

    let conflated = conflate_buildings(origin, &all_candidates, &ConflateOptions::default());
    let mut height_quality = zero_height_quality_counts();
    for b in &conflated.buildings {
        *height_quality
            .entry(b.height_quality.as_str().to_string())
            .or_insert(0) += 1;
    }

    let terrain = existing.and_then(|e| e.terrain.clone());
    let terrain_ref = existing.and_then(|e| e.terrain_ref.clone());
    let terrain_quality = existing.and_then(|e| e.terrain_quality.clone());
    if let Some(prev) = existing {
        for f in &prev.failures {
            if !failures.contains(f) {
                failures.push(f.clone());
            }
        }
    }

    let scene = Scene {
        origin,
        buildings: conflated.buildings,
        vegetation,
        terrain: terrain_ref.clone(),
    };
    let building_count = scene.buildings.len();
    let vegetation_count = scene.vegetation.len();
    let conflict_count = conflated.metrics.conflicts;
    let elapsed = (clock.now_ms() - t0).max(0.0);

    Ok(LoadedScene {
        scene,
        candidates: all_candidates,
        terrain,
        building_count,
        vegetation_count,
        height_quality,
        sources,
        terrain_ref,
        terrain_quality,
        metrics: conflated.metrics,
        conflict_count,
        rejected_by_provider,
        failures,
        timings_ms: SceneTimingsMs {
            buildings: elapsed,
            terrain: 0.0,
            total: elapsed,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ZeroClock;
    use serde_json::json;

    #[test]
    fn import_provider_json_is_order_invariant_preserves_building_parts_and_replaces_same_provider()
    {
        let origin = SceneOrigin {
            lon: 11.5757,
            lat: 48.1373,
        };
        let osm_json = json!({
            "elements": [
                { "type": "node", "id": 1, "lon": 11.5756, "lat": 48.1372 },
                { "type": "node", "id": 2, "lon": 11.5758, "lat": 48.1372 },
                { "type": "node", "id": 3, "lon": 11.5758, "lat": 48.1374 },
                { "type": "node", "id": 4, "lon": 11.5756, "lat": 48.1374 },
                { "type": "way", "id": 500, "nodes": [1, 2, 3, 4, 1], "tags": { "building": "yes", "height": "12" } }
            ]
        })
        .to_string();

        let overture_json = json!({
            "type": "FeatureCollection",
            "features": [{
                "type": "Feature",
                "id": "gers-500",
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[
                        [11.5756, 48.1372],
                        [11.5758, 48.1372],
                        [11.5758, 48.1374],
                        [11.5756, 48.1374],
                        [11.5756, 48.1372]
                    ]]
                },
                "properties": {
                    "height": 22.5,
                    "sources": [{ "dataset": "OpenStreetMap", "record_id": "w500" }]
                }
            }]
        })
        .to_string();

        // 1. Order invariance: OSM -> Overture == Overture -> OSM.
        let osm_first = import_provider_json(&osm_json, origin, None, &ZeroClock).unwrap();
        let osm_then_ov =
            import_provider_json(&overture_json, origin, Some(&osm_first), &ZeroClock).unwrap();

        let ov_first = import_provider_json(&overture_json, origin, None, &ZeroClock).unwrap();
        let ov_then_osm =
            import_provider_json(&osm_json, origin, Some(&ov_first), &ZeroClock).unwrap();

        assert_eq!(osm_then_ov.scene.buildings, ov_then_osm.scene.buildings);
        assert_eq!(osm_then_ov.metrics, ov_then_osm.metrics);
        assert_eq!(osm_then_ov.conflict_count, ov_then_osm.conflict_count);

        // 2. Replacing Overture with a second Overture document drops gers-500 without losing OSM way/500.
        let overture_other = json!({
            "type": "FeatureCollection",
            "features": [{
                "type": "Feature",
                "id": "gers-other",
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[
                        [11.5762, 48.1372],
                        [11.5764, 48.1372],
                        [11.5764, 48.1374],
                        [11.5762, 48.1374],
                        [11.5762, 48.1372]
                    ]]
                },
                "properties": { "height": 9.0 }
            }]
        })
        .to_string();
        let replaced =
            import_provider_json(&overture_other, origin, Some(&osm_then_ov), &ZeroClock).unwrap();
        assert_eq!(replaced.building_count, 2);
        assert!(
            replaced
                .scene
                .buildings
                .iter()
                .any(|b| b.id == "osm:way/500" && b.roof_height == 12.0)
        );
        assert!(
            replaced
                .scene
                .buildings
                .iter()
                .any(|b| b.id == "overture:gers-other")
        );

        // 3. CityJSON Building + BuildingPart keeps `is_part` distinct across subsequent OSM import.
        let cityjson_parts = json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "parent": {
                    "type": "Building",
                    "children": ["wing"],
                    "geometry": [{ "type": "Solid", "lod": "1", "boundaries": [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]] }]
                },
                "wing": {
                    "type": "BuildingPart",
                    "parents": ["parent"],
                    "geometry": [{ "type": "Solid", "lod": "2", "boundaries": [[[[0, 1, 2, 3]], [[8, 9, 10, 11]]]] }]
                }
            },
            "vertices": [
                [0, 0, 0], [2, 0, 0], [2, 2, 0], [0, 2, 0],
                [0, 0, 10], [2, 0, 10], [2, 2, 10], [0, 2, 10],
                [0, 0, 16], [2, 0, 16], [2, 2, 16], [0, 2, 16]
            ],
            "transform": { "scale": [0.0001, 0.0001, 1.0], "translate": [11.5770, 48.1372, 0.0] }
        })
        .to_string();
        let cj_loaded = import_provider_json(&cityjson_parts, origin, None, &ZeroClock).unwrap();
        assert_eq!(cj_loaded.building_count, 2);
        let cj_plus_osm =
            import_provider_json(&osm_json, origin, Some(&cj_loaded), &ZeroClock).unwrap();
        assert_eq!(cj_plus_osm.building_count, 3);
        assert!(
            cj_plus_osm
                .scene
                .buildings
                .iter()
                .any(|b| b.id == "cityjson:wing")
        );
        assert!(
            cj_plus_osm
                .scene
                .buildings
                .iter()
                .any(|b| b.id == "cityjson:parent")
        );
    }
}
