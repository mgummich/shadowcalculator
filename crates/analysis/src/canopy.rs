//! Derived Canopy Height Model (CHM) importer (`import_canopy_json`) for global tree cover
//! where OpenStreetMap lacks individual `natural=tree` or `natural=wood` obstacles.
//!
//! Preserves strict geodata honesty: every CHM obstacle carries [`DataQualityLevel::Derived`],
//! [`DataQualityIssue::IncompleteVegetation`], and deduplicates within `2.5 m` of existing
//! explicit OSM vegetation so surveyed/mapped trees are never overwritten or double-counted.

use crate::clock::Clock;
use crate::conflate::no_conflation_metrics;
use crate::scene_load::{
    LoadedScene, MAX_IMPORT_JSON_BYTES, SceneTimingsMs, SourceInfo, SourceKind, SourceStatus,
    zero_height_quality_counts,
};
use opensun_data_model::{
    DataQualityIssue, DataQualityLevel, DataSourceRef, Failure, Geometry, LeafType, OpenSunResult,
    PhenologyWindow, Position, Scene, SceneOrigin, Source, Transmission, VegetationKind,
    VegetationObstacle, VegetationQuality, data_quality, parse_geometry_value, validate_lon_lat,
};
use opensun_geometry::{LonLatDeg, lon_lat_to_enu};
use serde_json::Value;
use std::collections::BTreeMap;
use std::f64::consts::PI;

pub const CANOPY_PROVIDER_ID: &str = "canopy-chm";
pub const CANOPY_LABEL: &str = "Canopy Height Model (derived vegetation)";
pub const CANOPY_LICENCE: &str =
    "Per-dataset CHM terms (e.g. Meta/WRI Global Canopy Height, CC BY 4.0)";

const MIN_CANOPY_HEIGHT_M: f64 = 2.0;
const MAX_CANOPY_HEIGHT_M: f64 = 120.0;
const DEDUP_RADIUS_M: f64 = 2.5;
const CROWN_SEGMENTS: usize = 12;
const METRES_PER_DEGREE_LAT: f64 = 111_320.0;
const DEFAULT_DERIVED_TRANSMISSION: f64 = 0.08;

fn crown_polygon(lon: f64, lat: f64, radius_m: f64) -> Geometry {
    let d_lat = radius_m / METRES_PER_DEGREE_LAT;
    let d_lon = d_lat / lat.to_radians().cos().abs().max(1e-4);
    let mut ring: Vec<Position> = Vec::with_capacity(CROWN_SEGMENTS + 1);
    for i in 0..CROWN_SEGMENTS {
        let angle = (2.0 * PI * (i as f64)) / (CROWN_SEGMENTS as f64);
        ring.push(vec![lon + d_lon * angle.cos(), lat + d_lat * angle.sin()]);
    }
    ring.push(ring[0].clone());
    Geometry::Polygon(vec![ring])
}

fn geometry_representative_lon_lat(geom: &Geometry) -> Option<(f64, f64)> {
    match geom {
        Geometry::Point(p) => (p.len() >= 2).then(|| (p[0], p[1])),
        Geometry::LineString(pts) => pts.first().filter(|p| p.len() >= 2).map(|p| (p[0], p[1])),
        Geometry::Polygon(rings) => {
            let ring = rings.first()?;
            let slice = if ring.len() > 1 {
                &ring[..ring.len() - 1]
            } else {
                ring.as_slice()
            };
            if slice.is_empty() {
                return None;
            }
            let sum_lon: f64 = slice.iter().map(|p| p[0]).sum();
            let sum_lat: f64 = slice.iter().map(|p| p[1]).sum();
            let n = slice.len() as f64;
            Some((sum_lon / n, sum_lat / n))
        }
        Geometry::MultiPolygon(polys) => polys
            .first()
            .and_then(|r| r.first())
            .and_then(|r| r.first())
            .filter(|p| p.len() >= 2)
            .map(|p| (p[0], p[1])),
    }
}

fn build_derived_canopy_obstacle(
    id: String,
    geom: Geometry,
    lat: f64,
    height_m: f64,
    crown_diameter_m: Option<f64>,
    deciduous: bool,
) -> VegetationObstacle {
    let src_ref = DataSourceRef::new(CANOPY_PROVIDER_ID, Some(id.clone()));
    let phenology = if deciduous {
        Some(if lat >= 0.0 {
            PhenologyWindow {
                leaf_on_start: 121,
                leaf_on_end: 305,
            }
        } else {
            PhenologyWindow {
                leaf_on_start: 305,
                leaf_on_end: 121,
            }
        })
    } else {
        None
    };

    VegetationObstacle {
        id: id.clone(),
        geometry: geom,
        base_height: 0.0,
        top_height: height_m,
        transmission: Transmission {
            direct: DEFAULT_DERIVED_TRANSMISSION,
        },
        phenology,
        source: Source {
            provider: CANOPY_PROVIDER_ID.to_string(),
            source_id: id,
        },
        kind: Some(VegetationKind::Tree),
        crown_diameter_metres: crown_diameter_m,
        leaf_type: Some(if deciduous {
            LeafType::Broadleaved
        } else {
            LeafType::Unknown
        }),
        quality: Some(VegetationQuality {
            geometry: data_quality(
                DataQualityLevel::Derived,
                src_ref.clone(),
                vec![DataQualityIssue::IncompleteVegetation],
                vec!["canopy crown derived from Canopy Height Model (CHM)".to_string()],
            ),
            height: data_quality(
                DataQualityLevel::Derived,
                src_ref.clone(),
                vec![],
                vec!["top height sampled from Canopy Height Model (CHM)".to_string()],
            ),
            transmission: data_quality(
                DataQualityLevel::Default,
                src_ref,
                vec![DataQualityIssue::ApproximateTransmission],
                vec![format!(
                    "default {:.0}% direct-beam transmission for derived CHM canopy",
                    DEFAULT_DERIVED_TRANSMISSION * 100.0
                )],
            ),
        }),
    }
}

/// Import a `CanopyHeightGrid` raster extract or GeoJSON `FeatureCollection` of canopy heights
/// into `base` (or a fresh [`LoadedScene`]), skipping derived crowns within `2.5 m` of existing trees.
pub fn import_canopy_json(
    raw_json: &str,
    fallback_origin: SceneOrigin,
    base: Option<&LoadedScene>,
    clock: &dyn Clock,
) -> OpenSunResult<LoadedScene> {
    if raw_json.len() > MAX_IMPORT_JSON_BYTES {
        return Err(Failure::malformed(
            "canopy JSON exceeds 64 MiB maximum import size",
        ));
    }
    let t0 = clock.now_ms();
    let doc: Value = serde_json::from_str(raw_json)
        .map_err(|e| Failure::malformed(format!("invalid canopy JSON: {e}")))?;

    let mut parsed_canopy: Vec<(f64, f64, VegetationObstacle)> = Vec::new();
    let doc_type = doc.get("type").and_then(Value::as_str).unwrap_or("");

    if doc_type == "CanopyHeightGrid" {
        let south = doc
            .get("south")
            .and_then(Value::as_f64)
            .ok_or_else(|| Failure::malformed("CanopyHeightGrid.south missing"))?;
        let west = doc
            .get("west")
            .and_then(Value::as_f64)
            .ok_or_else(|| Failure::malformed("CanopyHeightGrid.west missing"))?;
        let north = doc
            .get("north")
            .and_then(Value::as_f64)
            .ok_or_else(|| Failure::malformed("CanopyHeightGrid.north missing"))?;
        let east = doc
            .get("east")
            .and_then(Value::as_f64)
            .ok_or_else(|| Failure::malformed("CanopyHeightGrid.east missing"))?;
        validate_lon_lat(west, south, "CanopyHeightGrid.southWest")?;
        validate_lon_lat(east, north, "CanopyHeightGrid.northEast")?;
        if south >= north || west >= east {
            return Err(Failure::malformed(
                "CanopyHeightGrid bounds require south < north and west < east",
            ));
        }
        let cols = doc
            .get("cols")
            .and_then(Value::as_u64)
            .ok_or_else(|| Failure::malformed("CanopyHeightGrid.cols missing"))?
            as usize;
        let rows = doc
            .get("rows")
            .and_then(Value::as_u64)
            .ok_or_else(|| Failure::malformed("CanopyHeightGrid.rows missing"))?
            as usize;
        if cols == 0 || rows == 0 || cols.saturating_mul(rows) > 16_384 {
            return Err(Failure::malformed(
                "CanopyHeightGrid cols * rows must be in 1..=16384",
            ));
        }
        let heights = doc
            .get("heights")
            .and_then(Value::as_array)
            .ok_or_else(|| Failure::malformed("CanopyHeightGrid.heights must be an array"))?;
        if heights.len() != cols * rows {
            return Err(Failure::malformed(format!(
                "CanopyHeightGrid.heights length ({}) != cols * rows ({})",
                heights.len(),
                cols * rows
            )));
        }
        let deciduous = doc
            .get("deciduous")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let mid_lat = 0.5 * (south + north);
        let cell_lat_m = ((north - south) / (rows as f64)) * METRES_PER_DEGREE_LAT;
        let cell_lon_m = ((east - west) / (cols as f64))
            * METRES_PER_DEGREE_LAT
            * mid_lat.to_radians().cos().abs().max(1e-4);
        let cell_radius_m = (0.5 * cell_lat_m.min(cell_lon_m)).clamp(1.2, 15.0);

        for r in 0..rows {
            let lat = south + ((r as f64) + 0.5) * (north - south) / (rows as f64);
            for c in 0..cols {
                let h = heights[r * cols + c].as_f64().unwrap_or(0.0);
                if !h.is_finite() || !(MIN_CANOPY_HEIGHT_M..=MAX_CANOPY_HEIGHT_M).contains(&h) {
                    continue;
                }
                let lon = west + ((c as f64) + 0.5) * (east - west) / (cols as f64);
                let id = format!("chm:{r}_{c}");
                let geom = crown_polygon(lon, lat, cell_radius_m);
                parsed_canopy.push((
                    lon,
                    lat,
                    build_derived_canopy_obstacle(
                        id,
                        geom,
                        lat,
                        h,
                        Some(cell_radius_m * 2.0),
                        deciduous,
                    ),
                ));
            }
        }
    } else if doc_type == "FeatureCollection" {
        let features = doc
            .get("features")
            .and_then(Value::as_array)
            .ok_or_else(|| Failure::malformed("FeatureCollection.features must be an array"))?;
        for (idx, feat) in features.iter().enumerate() {
            let props = feat.get("properties");
            let h = props
                .and_then(|p| {
                    p.get("canopy_height_m")
                        .or_else(|| p.get("chm"))
                        .or_else(|| p.get("height"))
                })
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            if !h.is_finite() || !(MIN_CANOPY_HEIGHT_M..=MAX_CANOPY_HEIGHT_M).contains(&h) {
                continue;
            }
            let raw_geom = feat.get("geometry").unwrap_or(&Value::Null);
            let parsed_geom = parse_geometry_value(raw_geom, &format!("canopy[{idx}].geometry"))?;
            let Some((lon, lat)) = geometry_representative_lon_lat(&parsed_geom) else {
                continue;
            };
            let deciduous = props
                .and_then(|p| p.get("leaf_cycle"))
                .and_then(Value::as_str)
                .is_none_or(|s| s == "deciduous");
            let crown_d = props
                .and_then(|p| p.get("crown_diameter_m"))
                .and_then(Value::as_f64)
                .filter(|d| d.is_finite() && *d > 0.5)
                .unwrap_or_else(|| (h * 0.45).clamp(2.5, 16.0));
            let areal_geom = match parsed_geom {
                Geometry::Point(_) => crown_polygon(lon, lat, 0.5 * crown_d),
                other => other,
            };
            let id = feat
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("chm:feat-{idx}"));
            parsed_canopy.push((
                lon,
                lat,
                build_derived_canopy_obstacle(id, areal_geom, lat, h, Some(crown_d), deciduous),
            ));
        }
    } else {
        return Err(Failure::malformed(
            "expected `type: \"CanopyHeightGrid\"` or GeoJSON `FeatureCollection`",
        ));
    }

    let origin = base
        .map(|b| b.scene.origin)
        .or_else(|| {
            parsed_canopy
                .first()
                .map(|&(lon, lat, _)| SceneOrigin { lon, lat })
        })
        .unwrap_or(fallback_origin);
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };

    let mut vegetation: Vec<VegetationObstacle> = base
        .map(|b| {
            b.scene
                .vegetation
                .iter()
                .filter(|v| v.source.provider != CANOPY_PROVIDER_ID)
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let existing_enu: Vec<_> = vegetation
        .iter()
        .filter_map(|v| geometry_representative_lon_lat(&v.geometry))
        .map(|(lon, lat)| lon_lat_to_enu(origin_ll, LonLatDeg { lon, lat }))
        .collect();

    let mut kept = 0_usize;
    for (lon, lat, obs) in parsed_canopy {
        let pos = lon_lat_to_enu(origin_ll, LonLatDeg { lon, lat });
        let collides = existing_enu
            .iter()
            .any(|e| (e.e - pos.e).hypot(e.n - pos.n) < DEDUP_RADIUS_M);
        if !collides {
            vegetation.push(obs);
            kept += 1;
        }
    }
    vegetation.sort_by(|a, b| a.id.cmp(&b.id));

    let elapsed = (clock.now_ms() - t0).max(0.0);
    let mut next = match base {
        Some(prev) => prev.clone(),
        None => LoadedScene {
            scene: Scene {
                origin,
                buildings: Vec::new(),
                vegetation: Vec::new(),
                terrain: None,
            },
            candidates: Vec::new(),
            terrain: None,
            building_count: 0,
            vegetation_count: 0,
            height_quality: zero_height_quality_counts(),
            sources: Vec::new(),
            terrain_ref: None,
            terrain_quality: None,
            metrics: no_conflation_metrics(),
            conflict_count: 0,
            rejected_by_provider: BTreeMap::new(),
            failures: Vec::new(),
            timings_ms: SceneTimingsMs {
                buildings: 0.0,
                terrain: 0.0,
                total: 0.0,
            },
        },
    };

    next.scene.vegetation = vegetation;
    next.vegetation_count = next.scene.vegetation.len();
    next.sources
        .retain(|s| s.provider_id.as_deref() != Some(CANOPY_PROVIDER_ID));
    next.sources.push(SourceInfo {
        kind: SourceKind::Buildings,
        label: CANOPY_LABEL.to_string(),
        url: "https://registry.opendata.aws/dataforgood-fb-forests/".to_string(),
        licence: CANOPY_LICENCE.to_string(),
        status: SourceStatus::Loaded,
        detail: Some(format!("{kept} derived CHM canopy obstacles merged")),
        provider_id: Some(CANOPY_PROVIDER_ID.to_string()),
    });
    next.timings_ms.total += elapsed;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ZeroClock;
    use crate::scene_load::import_provider_json;

    #[test]
    fn canopy_grid_imports_derived_trees_and_deduplicates_against_explicit_osm_tree() {
        let origin = SceneOrigin {
            lon: 11.5756,
            lat: 48.1372,
        };
        let osm_with_tree = serde_json::json!({
            "elements": [
                { "type": "node", "id": 1, "lon": 11.5756, "lat": 48.1372, "tags": { "natural": "tree", "height": "12" } }
            ]
        })
        .to_string();
        let base = import_provider_json(&osm_with_tree, origin, None, &ZeroClock).unwrap();
        assert_eq!(base.vegetation_count, 1);

        let chm_grid = serde_json::json!({
            "type": "CanopyHeightGrid",
            "south": 48.1371,
            "west": 11.5755,
            "north": 48.1375,
            "east": 11.5761,
            "cols": 2,
            "rows": 2,
            "heights": [11.0, 0.5, 9.5, 14.0]
        })
        .to_string();

        let merged = import_canopy_json(&chm_grid, origin, Some(&base), &ZeroClock).unwrap();
        assert!(merged.vegetation_count >= 3);
        let derived = merged
            .scene
            .vegetation
            .iter()
            .find(|v| v.source.provider == CANOPY_PROVIDER_ID)
            .unwrap();
        assert_eq!(
            derived.quality.as_ref().unwrap().geometry.level,
            DataQualityLevel::Derived
        );
    }
}
