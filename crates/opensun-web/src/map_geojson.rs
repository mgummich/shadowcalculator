//! Display-edge GeoJSON builders and MapLibre paint expressions.
//! Pure data shaping over [`Scene`](opensun_data_model::Scene) and [`SceneShadows`].

use opensun_data_model::{
    BuildingObstacle, DataQualityLevel, Geometry, HeightQuality, SceneOrigin, VegetationObstacle,
};
use opensun_geometry::{
    LonLatDeg, PolygonWithHoles, PrismShadow, ShadowSkipReason, Vec2, enu_to_lon_lat,
};
use opensun_shadow_cpu::{SceneShadows, SpatialGridResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub fn height_quality_color(q: HeightQuality) -> &'static str {
    match q {
        HeightQuality::Surveyed => "#2b6cb0",
        HeightQuality::Explicit => "#38a169",
        HeightQuality::Derived => "#805ad5",
        HeightQuality::Levels => "#d69e2e",
        HeightQuality::Inferred => "#dd6b20",
        HeightQuality::Default => "#c53030",
    }
}

pub fn height_quality_label(q: HeightQuality) -> &'static str {
    match q {
        HeightQuality::Surveyed => "Surveyed",
        HeightQuality::Explicit => "Explicit height",
        HeightQuality::Derived => "Derived from source geometry",
        HeightQuality::Levels => "Estimated from storeys",
        HeightQuality::Inferred => "Inferred (guessed)",
        HeightQuality::Default => "Default (unknown)",
    }
}

/// MapLibre `match` expression derived from [`HeightQuality::ALL`] so no tier can fall through silently.
pub fn height_quality_color_match_expr() -> Value {
    let mut expr: Vec<Value> = vec![json!("match"), json!(["get", "heightQuality"])];
    for q in HeightQuality::ALL {
        expr.push(json!(q.as_str()));
        expr.push(json!(height_quality_color(q)));
    }
    expr.push(json!(height_quality_color(HeightQuality::Default)));
    Value::Array(expr)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QualityClass {
    Authoritative,
    Derived,
    InferredDefault,
    Conflict,
    Missing,
}

impl QualityClass {
    pub const ALL: [Self; 5] = [
        Self::Authoritative,
        Self::Derived,
        Self::InferredDefault,
        Self::Conflict,
        Self::Missing,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Authoritative => "authoritative",
            Self::Derived => "derived",
            Self::InferredDefault => "inferred-default",
            Self::Conflict => "conflict",
            Self::Missing => "missing",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Authoritative => "A",
            Self::Derived => "D",
            Self::InferredDefault => "I",
            Self::Conflict => "C",
            Self::Missing => "M",
        }
    }

    pub fn color(self) -> &'static str {
        match self {
            Self::Authoritative => "#2b6cb0",
            Self::Derived => "#d69e2e",
            Self::InferredDefault => "#dd6b20",
            Self::Conflict => "#9b2c2c",
            Self::Missing => "#718096",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Authoritative => "Authoritative / explicit",
            Self::Derived => "Derived",
            Self::InferredDefault => "Inferred / default",
            Self::Conflict => "Provider conflict",
            Self::Missing => "Missing / limited source",
        }
    }
}

pub fn quality_class_color_match_expr() -> Value {
    json!([
        "match",
        ["get", "qualityClass"],
        QualityClass::Authoritative.as_str(),
        QualityClass::Authoritative.color(),
        QualityClass::Derived.as_str(),
        QualityClass::Derived.color(),
        QualityClass::InferredDefault.as_str(),
        QualityClass::InferredDefault.color(),
        QualityClass::Conflict.as_str(),
        QualityClass::Conflict.color(),
        QualityClass::Missing.color(),
    ])
}

pub fn classify_building_quality(b: &BuildingObstacle) -> QualityClass {
    if b.conflicts.as_ref().is_some_and(|c| !c.is_empty()) {
        return QualityClass::Conflict;
    }
    match b.quality.as_ref().map(|q| q.height.level) {
        None => match b.height_quality {
            HeightQuality::Surveyed | HeightQuality::Explicit => QualityClass::Authoritative,
            HeightQuality::Derived | HeightQuality::Levels => QualityClass::Derived,
            HeightQuality::Inferred | HeightQuality::Default => QualityClass::InferredDefault,
        },
        Some(DataQualityLevel::Authoritative | DataQualityLevel::Explicit) => {
            QualityClass::Authoritative
        }
        Some(DataQualityLevel::Derived) => QualityClass::Derived,
        Some(DataQualityLevel::Inferred | DataQualityLevel::Default) => {
            QualityClass::InferredDefault
        }
        Some(DataQualityLevel::Unknown) => QualityClass::Missing,
    }
}

pub fn empty_feature_collection() -> Value {
    json!({
        "type": "FeatureCollection",
        "features": []
    })
}

pub fn buildings_to_geojson(buildings: &[BuildingObstacle]) -> Value {
    let features: Vec<Value> = buildings
        .iter()
        .map(|b| {
            json!({
                "type": "Feature",
                "properties": {
                    "id": b.id,
                    "heightQuality": b.height_quality.as_str(),
                    "baseHeight": b.base_height,
                    "roofHeight": b.roof_height,
                },
                "geometry": b.footprint,
            })
        })
        .collect();
    json!({
        "type": "FeatureCollection",
        "features": features,
    })
}

pub fn buildings_quality_to_geojson(buildings: &[BuildingObstacle]) -> Value {
    let features: Vec<Value> = buildings
        .iter()
        .map(|b| {
            let qc = classify_building_quality(b);
            json!({
                "type": "Feature",
                "properties": {
                    "id": b.id,
                    "qualityClass": qc.as_str(),
                    "qualityLabel": qc.label(),
                    "roofHeight": b.roof_height,
                },
                "geometry": b.footprint,
            })
        })
        .collect();
    json!({
        "type": "FeatureCollection",
        "features": features,
    })
}

/// 3D vegetation fill-extrusion GeoJSON.
/// Emits only `Polygon` and `MultiPolygon` obstacles; skips `Point` and `LineString` without inventing geometry.
pub fn vegetation_to_geojson(vegetation: &[VegetationObstacle]) -> Value {
    let mut features = Vec::new();
    for v in vegetation {
        match &v.geometry {
            Geometry::Polygon(_) | Geometry::MultiPolygon(_) => {
                features.push(json!({
                    "type": "Feature",
                    "properties": {
                        "id": v.id,
                        "baseHeight": v.base_height,
                        "topHeight": v.top_height,
                        "kind": v.kind.map(|k| k.as_str()),
                    },
                    "geometry": v.geometry,
                }));
            }
            Geometry::Point(_) | Geometry::LineString(_) => {}
        }
    }
    json!({
        "type": "FeatureCollection",
        "features": features,
    })
}

fn ring_to_lon_lat(origin: SceneOrigin, ring: &[Vec2]) -> Vec<[f64; 2]> {
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    let mut out: Vec<[f64; 2]> = ring
        .iter()
        .map(|&v| {
            let p = enu_to_lon_lat(origin_ll, v);
            [p.lon, p.lat]
        })
        .collect();
    if let Some(&first) = out.first() {
        out.push(first);
    }
    out
}

fn piece_to_lon_lat(origin: SceneOrigin, piece: &PolygonWithHoles) -> Vec<Vec<[f64; 2]>> {
    let mut coords = Vec::with_capacity(1 + piece.holes.len());
    coords.push(ring_to_lon_lat(origin, &piece.outer));
    for h in &piece.holes {
        coords.push(ring_to_lon_lat(origin, h));
    }
    coords
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowSkippedCount {
    pub total: usize,
    pub sun_below_min_altitude: usize,
    pub at_or_below_plane: usize,
}

/// Convert ENU projected shadows to WGS84 GeoJSON polygons with transmission-scaled fill opacity.
pub fn shadows_to_geojson(
    origin: SceneOrigin,
    scene_shadows: &SceneShadows,
) -> (Value, ShadowSkippedCount) {
    let mut features = Vec::new();
    let mut skipped = ShadowSkippedCount::default();

    for s in &scene_shadows.shadows {
        match &s.shadow {
            PrismShadow::None { reason } => {
                skipped.total += 1;
                match reason {
                    ShadowSkipReason::SunAtOrBelowMinAltitude => {
                        skipped.sun_below_min_altitude += 1;
                    }
                    ShadowSkipReason::PrismAtOrBelowPlane => {
                        skipped.at_or_below_plane += 1;
                    }
                }
            }
            PrismShadow::Shadow { pieces } => {
                let opacity = (0.35 * (1.0 - s.transmission.clamp(0.0, 1.0))).max(0.0);
                for piece in pieces {
                    features.push(json!({
                        "type": "Feature",
                        "properties": {
                            "obstacleId": s.obstacle_id,
                            "obstacleClass": s.obstacle_class,
                            "transmission": s.transmission,
                            "opacity": opacity,
                        },
                        "geometry": {
                            "type": "Polygon",
                            "coordinates": piece_to_lon_lat(origin, piece),
                        }
                    }));
                }
            }
        }
    }

    (
        json!({
            "type": "FeatureCollection",
            "features": features,
        }),
        skipped,
    )
}

fn sun_hours_tier(hours: f64) -> &'static str {
    if hours < 2.0 {
        "tier-0"
    } else if hours < 5.0 {
        "tier-1"
    } else if hours < 8.0 {
        "tier-2"
    } else if hours < 11.0 {
        "tier-3"
    } else {
        "tier-4"
    }
}

/// Convert a 2D [`SpatialGridResult`] into closed WGS84 cell polygons with BOTH a colour tier
/// and a numeric `"Xh"` text label so colour is never the sole information channel.
pub fn spatial_grid_to_geojson(grid: &SpatialGridResult) -> Value {
    if grid.cols == 0 || grid.rows == 0 || grid.cells.is_empty() {
        return empty_feature_collection();
    }
    let d_lon = (grid.bbox.east - grid.bbox.west) / (grid.cols as f64);
    let d_lat = (grid.bbox.north - grid.bbox.south) / (grid.rows as f64);
    let mut features = Vec::with_capacity(grid.cells.len());

    for cell in &grid.cells {
        let w0 = grid.bbox.west + (cell.col as f64) * d_lon;
        let w1 = w0 + d_lon;
        let s0 = grid.bbox.south + (cell.row as f64) * d_lat;
        let s1 = s0 + d_lat;
        features.push(json!({
            "type": "Feature",
            "properties": {
                "col": cell.col,
                "row": cell.row,
                "directSunHours": cell.direct_sun_hours,
                "directIrradiationWh": cell.direct_irradiation_wh_per_m2,
                "globalIrradiationKwh": cell.global_irradiation_wh_per_m2 / 1000.0,
                "svf": cell.svf_horizontal,
                "tier": sun_hours_tier(cell.direct_sun_hours),
                "label": format!("{:.1}h", cell.direct_sun_hours),
            },
            "geometry": {
                "type": "Polygon",
                "coordinates": [[
                    [w0, s0],
                    [w1, s0],
                    [w1, s1],
                    [w0, s1],
                    [w0, s0],
                ]],
            }
        }));
    }

    json!({
        "type": "FeatureCollection",
        "features": features,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify_scenes::{ORIGIN, verify_scene};
    use opensun_data_model::{Source, Transmission, VegetationKind};
    use opensun_shadow_cpu::{SunAngles, When, projected_shadows};
    use std::f64::consts::{FRAC_PI_4, PI};

    #[test]
    fn quality_geojson_maps_all_five_classes_and_single_letter_labels() {
        let vs = verify_scene("quality").unwrap();
        let fc = buildings_quality_to_geojson(&vs.loaded.scene.buildings);
        let features = fc["features"].as_array().unwrap();
        assert_eq!(features.len(), 5);

        let by_id = |id: &str| -> (String, String) {
            let f = features
                .iter()
                .find(|f| f["properties"]["id"] == id)
                .unwrap();
            (
                f["properties"]["qualityClass"]
                    .as_str()
                    .unwrap()
                    .to_string(),
                f["properties"]["qualityLabel"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            )
        };
        assert_eq!(
            by_id("q-authoritative"),
            ("authoritative".into(), "A".into())
        );
        assert_eq!(by_id("q-derived"), ("derived".into(), "D".into()));
        assert_eq!(by_id("q-conflict"), ("conflict".into(), "C".into()));
        assert_eq!(by_id("q-default"), ("inferred-default".into(), "I".into()));
        assert_eq!(by_id("q-geometry"), ("derived".into(), "D".into()));
    }

    #[test]
    fn vegetation_geojson_emits_polygons_and_skips_point_and_linestring() {
        let poly_ring = vec![vec![
            vec![11.575, 48.137],
            vec![11.576, 48.137],
            vec![11.576, 48.138],
            vec![11.575, 48.138],
            vec![11.575, 48.137],
        ]];
        let veg = vec![
            VegetationObstacle {
                id: "pt-tree".into(),
                geometry: Geometry::Point(vec![11.575, 48.137]),
                base_height: 0.0,
                top_height: 8.0,
                transmission: Transmission { direct: 0.2 },
                phenology: None,
                source: Source {
                    provider: "osm".into(),
                    source_id: "1".into(),
                },
                kind: Some(VegetationKind::Tree),
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            },
            VegetationObstacle {
                id: "line-hedge".into(),
                geometry: Geometry::LineString(vec![vec![11.575, 48.137], vec![11.576, 48.138]]),
                base_height: 0.0,
                top_height: 2.0,
                transmission: Transmission { direct: 0.1 },
                phenology: None,
                source: Source {
                    provider: "osm".into(),
                    source_id: "2".into(),
                },
                kind: Some(VegetationKind::Hedge),
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            },
            VegetationObstacle {
                id: "poly-wood".into(),
                geometry: Geometry::Polygon(poly_ring),
                base_height: 1.5,
                top_height: 14.0,
                transmission: Transmission { direct: 0.15 },
                phenology: None,
                source: Source {
                    provider: "osm".into(),
                    source_id: "3".into(),
                },
                kind: Some(VegetationKind::Wood),
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            },
        ];

        let fc = vegetation_to_geojson(&veg);
        let features = fc["features"].as_array().unwrap();
        assert_eq!(features.len(), 1);
        assert_eq!(features[0]["properties"]["id"], "poly-wood");
        assert_eq!(features[0]["properties"]["baseHeight"], 1.5);
        assert_eq!(features[0]["properties"]["topHeight"], 14.0);
        assert_eq!(features[0]["properties"]["kind"], "wood");
    }

    #[test]
    fn shadows_to_geojson_scales_canopy_opacity_and_counts_skips() {
        let mut scene = verify_scene("shadows").unwrap().loaded.scene;
        scene.vegetation.push(VegetationObstacle {
            id: "canopy-1".into(),
            geometry: Geometry::Polygon(vec![vec![
                vec![11.5760, 48.1372],
                vec![11.5762, 48.1372],
                vec![11.5762, 48.1374],
                vec![11.5760, 48.1374],
                vec![11.5760, 48.1372],
            ]]),
            base_height: 2.0,
            top_height: 10.0,
            transmission: Transmission { direct: 0.4 },
            phenology: None,
            source: Source {
                provider: "osm".into(),
                source_id: "canopy-1".into(),
            },
            kind: Some(VegetationKind::Wood),
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        });

        let sh = projected_shadows(
            &scene,
            When::Angles(SunAngles {
                altitude_rad: FRAC_PI_4,
                azimuth_rad: PI,
            }),
            None,
            None,
            None,
        )
        .unwrap();
        let (fc, skipped) = shadows_to_geojson(ORIGIN, &sh);
        assert_eq!(skipped.total, 0);
        let features = fc["features"].as_array().unwrap();
        let bldg_op = features
            .iter()
            .find(|f| f["properties"]["obstacleId"] == "cube-10m")
            .unwrap()["properties"]["opacity"]
            .as_f64()
            .unwrap();
        let veg_op = features
            .iter()
            .find(|f| f["properties"]["obstacleId"] == "canopy-1")
            .unwrap()["properties"]["opacity"]
            .as_f64()
            .unwrap();
        assert!((bldg_op - 0.35).abs() < 1e-12);
        assert!((veg_op - 0.35 * 0.6).abs() < 1e-12);
        assert!(veg_op < bldg_op);

        // Below-horizon sun skips all obstacles with sun_below_min_altitude counted.
        let night = projected_shadows(
            &scene,
            When::Angles(SunAngles {
                altitude_rad: -0.1,
                azimuth_rad: PI,
            }),
            None,
            None,
            None,
        )
        .unwrap();
        let (night_fc, night_skipped) = shadows_to_geojson(ORIGIN, &night);
        assert_eq!(night_fc["features"].as_array().unwrap().len(), 0);
        assert_eq!(night_skipped.total, 2);
        assert_eq!(night_skipped.sun_below_min_altitude, 2);
    }

    #[test]
    fn height_quality_match_expr_covers_all_six_tiers() {
        let expr = height_quality_color_match_expr();
        let arr = expr.as_array().unwrap();
        for q in HeightQuality::ALL {
            assert!(arr.contains(&json!(q.as_str())));
        }
    }

    #[test]
    fn spatial_grid_geojson_builds_closed_cells_with_tiers_and_text_labels() {
        use opensun_shadow_cpu::{SpatialGridBBox, SpatialGridCell};
        let grid = SpatialGridResult {
            bbox: SpatialGridBBox {
                south: 48.137,
                west: 11.575,
                north: 48.138,
                east: 11.576,
            },
            cols: 2,
            rows: 1,
            interval_minutes: 15.0,
            sample_count: 96,
            cells: vec![
                SpatialGridCell {
                    col: 0,
                    row: 0,
                    lon: 11.57525,
                    lat: 48.1375,
                    direct_sun_hours: 1.5,
                    direct_irradiation_wh_per_m2: 900.0,
                    global_irradiation_wh_per_m2: 1800.0,
                    svf_horizontal: 0.65,
                    svf_surface: 0.65,
                },
                SpatialGridCell {
                    col: 1,
                    row: 0,
                    lon: 11.57575,
                    lat: 48.1375,
                    direct_sun_hours: 12.25,
                    direct_irradiation_wh_per_m2: 6500.0,
                    global_irradiation_wh_per_m2: 7400.0,
                    svf_horizontal: 0.98,
                    svf_surface: 0.98,
                },
            ],
            min_direct_sun_hours: 1.5,
            max_direct_sun_hours: 12.25,
            mean_direct_sun_hours: 6.875,
            min_global_irradiation_wh_per_m2: 1800.0,
            max_global_irradiation_wh_per_m2: 7400.0,
            limitations: Vec::new(),
        };
        let fc = spatial_grid_to_geojson(&grid);
        let feats = fc["features"].as_array().unwrap();
        assert_eq!(feats.len(), 2);
        assert_eq!(feats[0]["properties"]["tier"], "tier-0");
        assert_eq!(feats[0]["properties"]["label"], "1.5h");
        assert_eq!(feats[1]["properties"]["tier"], "tier-4");
        assert_eq!(feats[1]["properties"]["label"], "12.2h");
    }
}
