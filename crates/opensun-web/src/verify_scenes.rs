//! Bundled synthetic verify scenes (`?scene=<id>`) for deterministic network-free verification.

use opensun_analysis::{
    LoadedScene, SceneTimingsMs, SourceInfo, SourceKind, SourceStatus, TerrainInput,
    no_conflation_metrics, zero_height_quality_counts,
};
use opensun_data_model::{
    BuildingObstacle, BuildingQuality, ConflictAlternative, ConflictField, DataQualityIssue,
    DataQualityLevel, DataQualityResult, DataSourceRef, Footprint, Geometry, HeightMethod,
    HeightQuality, LeafType, RoofResult, RoofShape, Scene, SceneOrigin, Source, SourceConflict,
    TerrainModel, TerrainRef, Transmission, VegetationKind, VegetationObstacle, VegetationQuality,
    data_quality,
};
use opensun_terrain::{
    DemTile, ElevationGrid, Tile, lon_lat_to_tile, tile_key, tile_pixel_to_lon_lat,
};
use std::collections::BTreeMap;
use std::f64::consts::PI;

pub const ORIGIN: SceneOrigin = SceneOrigin {
    lon: 11.5756,
    lat: 48.1372,
};

const RIDGE_HEIGHT_M: f32 = 500.0;

#[derive(Debug, Clone, PartialEq)]
pub struct VerifyScene {
    pub loaded: LoadedScene,
    pub observation_point: SceneOrigin,
    pub description: &'static str,
}

fn building(
    id: &str,
    height_quality: HeightQuality,
    center_e_m: f64,
    center_n_m: f64,
    half_size_m: f64,
    roof_height: f64,
) -> BuildingObstacle {
    let m_per_deg_lat = 111_320.0;
    let m_per_deg_lon = m_per_deg_lat * (ORIGIN.lat * PI / 180.0).cos();
    let c_lon = ORIGIN.lon + center_e_m / m_per_deg_lon;
    let c_lat = ORIGIN.lat + center_n_m / m_per_deg_lat;
    let d_lon = half_size_m / m_per_deg_lon;
    let d_lat = half_size_m / m_per_deg_lat;
    let ring = vec![
        vec![c_lon - d_lon, c_lat - d_lat],
        vec![c_lon + d_lon, c_lat - d_lat],
        vec![c_lon + d_lon, c_lat + d_lat],
        vec![c_lon - d_lon, c_lat + d_lat],
        vec![c_lon - d_lon, c_lat - d_lat],
    ];
    BuildingObstacle {
        id: id.to_string(),
        footprint: Footprint::Polygon(vec![ring]),
        base_height: 0.0,
        roof_height,
        height_quality,
        source: Source {
            provider: "synthetic-verify-scene".to_string(),
            source_id: id.to_string(),
        },
        quality: None,
        height_method: None,
        roof: None,
        conflicts: None,
        merged_from: None,
    }
}

fn absent_source(kind: SourceKind, label: &str) -> SourceInfo {
    SourceInfo {
        kind,
        label: label.to_string(),
        url: "n/a \u{2014} synthetic verify scene".to_string(),
        licence: "n/a".to_string(),
        status: SourceStatus::Absent,
        detail: Some("bundled synthetic scene: no provider was queried".to_string()),
        provider_id: None,
    }
}

fn empty_scene() -> Scene {
    Scene {
        origin: ORIGIN,
        buildings: Vec::new(),
        vegetation: Vec::new(),
        terrain: None,
    }
}

fn height_quality_counts(buildings: &[BuildingObstacle]) -> BTreeMap<String, usize> {
    let mut counts = zero_height_quality_counts();
    for b in buildings {
        *counts
            .entry(b.height_quality.as_str().to_string())
            .or_insert(0) += 1;
    }
    counts
}

fn loaded_from(
    scene: Scene,
    terrain: Option<TerrainInput>,
    terrain_source: Option<SourceInfo>,
    terrain_ref: Option<TerrainRef>,
    terrain_quality: Option<DataQualityResult>,
) -> LoadedScene {
    let conflict_count = scene
        .buildings
        .iter()
        .map(|b| b.conflicts.as_ref().map_or(0, Vec::len))
        .sum();
    let building_count = scene.buildings.len();
    let vegetation_count = scene.vegetation.len();
    let height_quality = height_quality_counts(&scene.buildings);

    LoadedScene {
        scene,
        candidates: Vec::new(),
        terrain,
        building_count,
        vegetation_count,
        height_quality,
        sources: vec![
            absent_source(
                SourceKind::Buildings,
                "Synthetic verify scene (no OSM query)",
            ),
            terrain_source.unwrap_or_else(|| {
                absent_source(SourceKind::Terrain, "Synthetic verify scene (no DEM query)")
            }),
        ],
        terrain_ref,
        terrain_quality,
        metrics: no_conflation_metrics(),
        conflict_count,
        rejected_by_provider: BTreeMap::new(),
        failures: Vec::new(),
        timings_ms: SceneTimingsMs {
            buildings: 0.0,
            terrain: 0.0,
            total: 0.0,
        },
    }
}

fn synthetic_elevation_grid(
    zoom: u32,
    tile_size: u32,
    elevation_at: impl Fn(f64, f64) -> f32,
) -> ElevationGrid {
    let centre = lon_lat_to_tile(ORIGIN.lon, ORIGIN.lat, zoom);
    let mut tiles = BTreeMap::new();
    for dx in -1..=1 {
        for dy in -1..=1 {
            let tile = Tile {
                z: zoom,
                x: centre.x + dx,
                y: centre.y + dy,
            };
            let mut heights = vec![0.0_f32; (tile_size * tile_size) as usize];
            for py in 0..tile_size {
                for px in 0..tile_size {
                    let ll = tile_pixel_to_lon_lat(tile, px, py, tile_size);
                    heights[(py * tile_size + px) as usize] = elevation_at(ll.lon, ll.lat);
                }
            }
            tiles.insert(
                tile_key(tile.x, tile.y),
                DemTile {
                    width: tile_size,
                    height: tile_size,
                    heights,
                },
            );
        }
    }
    ElevationGrid {
        zoom,
        tile_size,
        tiles,
    }
}

fn build_quality_scene() -> VerifyScene {
    let cityjson_lod2_ref = DataSourceRef {
        provider: "cityjson".to_string(),
        source_id: None,
        dataset: Some("Munich LoD2".to_string()),
        version: None,
    };
    let mut authoritative = building(
        "q-authoritative",
        HeightQuality::Surveyed,
        -30.0,
        15.0,
        8.0,
        22.0,
    );
    authoritative.source = Source {
        provider: "cityjson".to_string(),
        source_id: "q-authoritative".to_string(),
    };
    authoritative.height_method = Some(HeightMethod::AuthoritativeLod);
    authoritative.quality = Some(BuildingQuality {
        footprint: data_quality(
            DataQualityLevel::Authoritative,
            cityjson_lod2_ref.clone(),
            vec![],
            vec![],
        ),
        height: data_quality(
            DataQualityLevel::Authoritative,
            cityjson_lod2_ref.clone(),
            vec![],
            vec!["height taken directly from the surveyed LoD2 solid".to_string()],
        ),
        roof: Some(data_quality(
            DataQualityLevel::Authoritative,
            cityjson_lod2_ref.clone(),
            vec![],
            vec![],
        )),
    });
    authoritative.roof = Some(RoofResult {
        shape: RoofShape::Hipped,
        ridge_height: Some(24.0),
        quality: data_quality(
            DataQualityLevel::Authoritative,
            cityjson_lod2_ref,
            vec![],
            vec![],
        ),
        faces_3d: Vec::new(),
    });
    authoritative.merged_from = Some(vec![DataSourceRef::new(
        "cityjson",
        Some("q-authoritative".to_string()),
    )]);

    let osm_plain = DataSourceRef::new("osm", None);
    let mut derived = building("q-derived", HeightQuality::Levels, 0.0, 15.0, 7.0, 12.0);
    derived.source = Source {
        provider: "osm".to_string(),
        source_id: "q-derived".to_string(),
    };
    derived.height_method = Some(HeightMethod::Levels);
    derived.quality = Some(BuildingQuality {
        footprint: data_quality(
            DataQualityLevel::Explicit,
            osm_plain.clone(),
            vec![],
            vec![],
        ),
        height: data_quality(
            DataQualityLevel::Derived,
            osm_plain.clone(),
            vec![],
            vec![
                "4 storeys x 3.0 m per storey assumed (building:levels=4, no explicit height tag)"
                    .to_string(),
            ],
        ),
        roof: None,
    });
    derived.merged_from = Some(vec![DataSourceRef::new(
        "osm",
        Some("q-derived".to_string()),
    )]);

    let conflict_selected = DataSourceRef::new("osm", Some("q-conflict".to_string()));
    let conflict_alternative = DataSourceRef::new("overture", Some("q-conflict".to_string()));
    let mut conflict = building("q-conflict", HeightQuality::Explicit, 30.0, 15.0, 7.0, 14.0);
    conflict.source = Source {
        provider: "osm".to_string(),
        source_id: "q-conflict".to_string(),
    };
    conflict.height_method = Some(HeightMethod::ExplicitTag);
    conflict.quality = Some(BuildingQuality {
        footprint: data_quality(
            DataQualityLevel::Explicit,
            osm_plain.clone(),
            vec![],
            vec![],
        ),
        height: DataQualityResult {
            level: DataQualityLevel::Explicit,
            issues: vec![DataQualityIssue::ProviderConflict],
            sources: vec![conflict_selected.clone(), conflict_alternative.clone()],
            assumptions: vec![
                "kept OSM's explicit height tag over Overture's conflicting explicit height"
                    .to_string(),
            ],
        },
        roof: None,
    });
    conflict.conflicts = Some(vec![SourceConflict {
        field: ConflictField::Height,
        reason: "providers disagree at the same method rank (explicit-tag); resolved by provider trust order then candidate id, value NOT averaged".to_string(),
        selected: conflict_selected.clone(),
        alternatives: vec![ConflictAlternative {
            source: conflict_alternative.clone(),
            value: "18 m (explicit-tag)".to_string(),
        }],
    }]);
    conflict.merged_from = Some(vec![conflict_selected, conflict_alternative]);

    let mut defaulted = building("q-default", HeightQuality::Default, -15.0, -20.0, 6.0, 8.0);
    defaulted.source = Source {
        provider: "osm".to_string(),
        source_id: "q-default".to_string(),
    };
    defaulted.height_method = Some(HeightMethod::FallbackConstant);
    defaulted.quality = Some(BuildingQuality {
        footprint: data_quality(
            DataQualityLevel::Explicit,
            osm_plain.clone(),
            vec![],
            vec![],
        ),
        height: data_quality(
            DataQualityLevel::Default,
            osm_plain.clone(),
            vec![
                DataQualityIssue::MissingHeight,
                DataQualityIssue::DefaultHeight,
            ],
            vec![
                "no provider stated a height; blanket 8 m default applied during selection"
                    .to_string(),
            ],
        ),
        roof: None,
    });
    defaulted.merged_from = Some(vec![DataSourceRef::new(
        "osm",
        Some("q-default".to_string()),
    )]);

    let cityjson_plain = DataSourceRef::new("cityjson", None);
    let mut geometry_derived =
        building("q-geometry", HeightQuality::Derived, 15.0, -20.0, 6.0, 14.0);
    geometry_derived.source = Source {
        provider: "cityjson".to_string(),
        source_id: "q-geometry".to_string(),
    };
    geometry_derived.height_method = Some(HeightMethod::GeometryDerived);
    geometry_derived.quality = Some(BuildingQuality {
        footprint: data_quality(
            DataQualityLevel::Derived,
            cityjson_plain.clone(),
            vec![],
            vec![],
        ),
        height: data_quality(
            DataQualityLevel::Derived,
            cityjson_plain,
            vec![],
            vec![
                "extent of the source's own LoD 1 geometry (maxZ - minZ), not a stated height"
                    .to_string(),
            ],
        ),
        roof: None,
    });
    geometry_derived.merged_from = Some(vec![DataSourceRef::new(
        "cityjson",
        Some("q-geometry".to_string()),
    )]);

    let quality_vegetation = VegetationObstacle {
        id: "q-veg-1".to_string(),
        geometry: Geometry::Point(vec![ORIGIN.lon + 0.0006, ORIGIN.lat - 0.0003]),
        base_height: 0.0,
        top_height: 9.0,
        transmission: Transmission { direct: 0.15 },
        phenology: None,
        source: Source {
            provider: "osm".to_string(),
            source_id: "q-veg-1".to_string(),
        },
        kind: Some(VegetationKind::Tree),
        crown_diameter_metres: None,
        leaf_type: Some(LeafType::Broadleaved),
        quality: Some(VegetationQuality {
            geometry: data_quality(
                DataQualityLevel::Explicit,
                osm_plain.clone(),
                vec![],
                vec![],
            ),
            height: data_quality(
                DataQualityLevel::Inferred,
                osm_plain.clone(),
                vec![],
                vec!["height inferred from OSM tree species typical height".to_string()],
            ),
            transmission: data_quality(
                DataQualityLevel::Inferred,
                osm_plain,
                vec![DataQualityIssue::ApproximateTransmission],
                vec![
                    "broadleaved canopy in leaf approximated at 15% direct-beam transmission"
                        .to_string(),
                ],
            ),
        }),
    };

    let terrain_ref = TerrainRef {
        provider: "synthetic-dsm".to_string(),
        dataset_id: "synthetic-dsm-30m".to_string(),
        resolution_metres: 30.0,
        model: TerrainModel::Dsm,
        vertical_datum: Some("EGM96".to_string()),
        version: Some("v2026".to_string()),
        quality: None,
    };

    let quality_scene = Scene {
        origin: ORIGIN,
        buildings: vec![
            authoritative,
            derived,
            conflict,
            defaulted,
            geometry_derived,
        ],
        vegetation: vec![quality_vegetation],
        terrain: Some(terrain_ref.clone()),
    };

    VerifyScene {
        loaded: loaded_from(
            quality_scene,
            None,
            Some(SourceInfo {
                kind: SourceKind::Terrain,
                label: "Synthetic DSM (quality fixture)".to_string(),
                url: "n/a \u{2014} synthetic verify scene".to_string(),
                licence: "n/a".to_string(),
                status: SourceStatus::Loaded,
                detail: Some("30 m resolution, no horizon march configured".to_string()),
                provider_id: None,
            }),
            Some(terrain_ref),
            Some(DataQualityResult {
                level: DataQualityLevel::Derived,
                issues: vec![DataQualityIssue::CoarseTerrain],
                sources: vec![DataSourceRef::new("synthetic-dsm", None)],
                assumptions: vec![
                    "DSM includes surface objects (vegetation/buildings); using it as bare ground may double-count height for obstacles already modelled separately".to_string(),
                ],
            }),
        ),
        observation_point: ORIGIN,
        description: "Quality/provenance fixture: one building per quality level, a provider conflict, a DSM terrain and one vegetation obstacle.",
    }
}

/// Look up one of the 6 deterministic bundled verify scenes (`solar`, `buildings`, `terrain`, `shadows`, `exposure`, `quality`).
pub fn verify_scene(id: &str) -> Option<VerifyScene> {
    match id {
        "solar" => Some(VerifyScene {
            loaded: loaded_from(empty_scene(), None, None, None, None),
            observation_point: ORIGIN,
            description: "No obstacles: sun position readout only.",
        }),
        "buildings" => {
            let scene = Scene {
                origin: ORIGIN,
                buildings: vec![
                    building(
                        "b-surveyed",
                        HeightQuality::Surveyed,
                        -40.0,
                        20.0,
                        10.0,
                        18.0,
                    ),
                    building(
                        "b-explicit",
                        HeightQuality::Explicit,
                        -10.0,
                        20.0,
                        8.0,
                        12.0,
                    ),
                    building("b-levels", HeightQuality::Levels, 20.0, 20.0, 8.0, 15.0),
                    building("b-inferred", HeightQuality::Inferred, 40.0, -10.0, 9.0, 9.0),
                    building("b-default", HeightQuality::Default, 0.0, -30.0, 7.0, 6.0),
                ],
                vegetation: Vec::new(),
                terrain: None,
            };
            Some(VerifyScene {
                loaded: loaded_from(scene, None, None, None, None),
                observation_point: ORIGIN,
                description: "Five synthetic buildings with mixed heightQuality: surveyed, explicit, levels, inferred, default.",
            })
        }
        "terrain" => {
            let m_per_deg_lon = 111_320.0 * (ORIGIN.lat * PI / 180.0).cos();
            let ridge_lon = ORIGIN.lon - 800.0 / m_per_deg_lon;
            let grid = synthetic_elevation_grid(11, 64, |lon, _lat| {
                if lon < ridge_lon { RIDGE_HEIGHT_M } else { 0.0 }
            });
            let terrain_input = TerrainInput {
                grid,
                step_metres: Some(100.0),
                max_distance_metres: Some(3000.0),
            };
            let terrain_source = SourceInfo {
                kind: SourceKind::Terrain,
                label: "Synthetic ridge DEM".to_string(),
                url: "n/a \u{2014} synthetic verify scene".to_string(),
                licence: "n/a".to_string(),
                status: SourceStatus::Loaded,
                detail: Some("500 m ridge ~800 m west of the origin".to_string()),
                provider_id: None,
            };
            Some(VerifyScene {
                loaded: loaded_from(
                    empty_scene(),
                    Some(terrain_input),
                    Some(terrain_source),
                    None,
                    None,
                ),
                observation_point: ORIGIN,
                description: "A synthetic 500 m ridge west of the origin, tall enough to block a low sun near sunset (azimuth ~270deg).",
            })
        }
        "shadows" => {
            let scene = Scene {
                origin: ORIGIN,
                buildings: vec![building(
                    "cube-10m",
                    HeightQuality::Explicit,
                    0.0,
                    0.0,
                    5.0,
                    10.0,
                )],
                vegetation: Vec::new(),
                terrain: None,
            };
            Some(VerifyScene {
                loaded: loaded_from(scene, None, None, None, None),
                observation_point: SceneOrigin {
                    lon: ORIGIN.lon,
                    lat: ORIGIN.lat - 20.0 / 111_320.0,
                },
                description: "A single 10 m cube; at the pinned `t` the sun sits close to 45deg altitude due south.",
            })
        }
        "exposure" => {
            let scene = Scene {
                origin: ORIGIN,
                buildings: vec![building(
                    "blocker",
                    HeightQuality::Explicit,
                    -15.0,
                    0.0,
                    8.0,
                    20.0,
                )],
                vegetation: Vec::new(),
                terrain: None,
            };
            Some(VerifyScene {
                loaded: loaded_from(scene, None, None, None, None),
                observation_point: ORIGIN,
                description: "A point with an obstacle to its west: a known sunny-then-shaded daily pattern.",
            })
        }
        "quality" => Some(build_quality_scene()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{VERIFY_SCENE_IDS, parse_iso8601_instant};
    use opensun_analysis::{Occlusion, PointAnalysisRequest, ZeroClock, analyze_point};

    #[test]
    fn all_six_verify_scenes_build_with_expected_counts_and_provenance() {
        for id in VERIFY_SCENE_IDS {
            assert!(verify_scene(id).is_some(), "missing verify scene `{id}`");
        }
        assert!(verify_scene("unknown").is_none());

        let b = verify_scene("buildings").unwrap();
        assert_eq!(b.loaded.building_count, 5);
        assert_eq!(b.loaded.height_quality.get("surveyed"), Some(&1));
        assert_eq!(b.loaded.height_quality.get("derived"), Some(&0));

        let q = verify_scene("quality").unwrap();
        assert_eq!(q.loaded.building_count, 5);
        assert_eq!(q.loaded.vegetation_count, 1);
        assert_eq!(q.loaded.conflict_count, 1);
        assert_eq!(q.loaded.height_quality.get("derived"), Some(&1));
        let auth = q
            .loaded
            .scene
            .buildings
            .iter()
            .find(|x| x.id == "q-authoritative")
            .unwrap();
        assert_eq!(auth.roof.as_ref().unwrap().ridge_height, Some(24.0));
        assert!(auth.roof.as_ref().unwrap().ridge_height.unwrap() > auth.roof_height);

        let tr = q.loaded.terrain_ref.as_ref().unwrap();
        assert_eq!(tr.model, TerrainModel::Dsm);
        assert_eq!(tr.resolution_metres, 30.0);
        assert_eq!(tr.vertical_datum.as_deref(), Some("EGM96"));
        assert!(q.loaded.terrain_quality.as_ref().unwrap().assumptions[0].contains("double-count"));
    }

    #[test]
    fn terrain_verify_scene_blocks_low_western_sun_with_horizon_between_10_and_40_deg() {
        let vs = verify_scene("terrain").unwrap();
        let ts = parse_iso8601_instant("2026-06-21T16:20:00Z").unwrap();
        let analysis = analyze_point(
            &PointAnalysisRequest {
                loaded: &vs.loaded,
                lon: vs.observation_point.lon,
                lat: vs.observation_point.lat,
                observer_height_metres: None,
                timestamp: ts,
                interval_minutes: None,
                surface: None,
                linke_turbidity: None,
            },
            &ZeroClock,
        )
        .unwrap();

        match analysis.visibility.occlusion {
            Occlusion::Terrain {
                horizon_altitude_rad,
            } => {
                let deg = horizon_altitude_rad.to_degrees();
                assert!(
                    deg > 10.0 && deg < 40.0,
                    "expected horizon in (10, 40) deg, got {deg}"
                );
            }
            other => panic!("expected Terrain occlusion, got {other:?}"),
        }
    }
}
