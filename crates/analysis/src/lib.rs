//! Scene orchestration, multi-provider conflation, static import, point & annual analysis (`opensun-analysis`).

pub mod canopy;
pub mod climate;
pub mod clock;
pub mod conflate;
pub mod footprint_overlap;
pub mod geo;
pub mod point_analysis;
pub mod sandbox;
pub mod scene_load;
pub mod spatial_grid;
pub mod surface_solar;

pub use canopy::{CANOPY_LABEL, CANOPY_LICENCE, CANOPY_PROVIDER_ID, import_canopy_json};
pub use climate::parse_pvgis_monthly_json;
#[cfg(not(target_arch = "wasm32"))]
pub use clock::StdClock;
pub use clock::{Clock, ZeroClock};
pub use conflate::{
    CandidateGroup, ConflateMetrics, ConflateOptions, ConflateResult, MatchedBy,
    conflate_buildings, no_conflation_metrics, zero_height_by_method,
};
pub use footprint_overlap::{
    MetricFootprint, bounds_disjoint, centroid_distance_metres, footprint_iou, to_metric_footprint,
};
pub use geo::{AnalysisBBox, SolarDay, bbox_around, solar_day_window};
pub use point_analysis::{
    AnalysisTimingsMs, AnnualAnalysis, AnnualAnalysisRequest, PointAnalysis, PointAnalysisRequest,
    analyze_annual, analyze_annual_with_climate, analyze_annual_with_prepared, analyze_point,
    analyze_point_with_prepared,
};
pub use sandbox::{
    SANDBOX_LABEL, SANDBOX_PROVIDER_ID, SandboxBuildingSpec, SandboxTreeSpec, add_sandbox_building,
    add_sandbox_tree, import_obj_massing, override_building_height, remove_scene_obstacle,
};
pub use scene_load::{
    BUILDINGS_LABEL, BUILDINGS_LICENCE, CITYJSON_LABEL, CITYJSON_LICENCE, CITYJSON_URL,
    LoadedScene, MAX_IMPORT_JSON_BYTES, OVERTURE_LABEL, OVERTURE_LICENCE, OVERTURE_URL,
    SceneLoadOptions, SceneTimingsMs, SourceInfo, SourceKind, SourceStatus, import_provider_json,
    load_scene, zero_height_quality_counts,
};
pub use spatial_grid::{
    EmulatorGpuExecutor, GpuGridExecutor, SpatialGridAnalysis, SpatialGridAnalysisRequest,
    analyze_spatial_grid,
};
pub use surface_solar::{SurfaceSolarAnalysis, SurfaceSolarAnalysisRequest, analyze_surface_solar};

// Re-export shadow-cpu, shadow-gpu, and transport trait types used by UI callers so UI need not couple providers directly.
pub use opensun_provider_osm::{OverpassFetchError, OverpassRawResponse, OverpassTransport};
pub use opensun_shadow_cpu::{
    AnnualExposure, AnnualSamplingMode, BuildingSolarSummary, CardinalDaySummary, CardinalDays,
    Exposure, ExposureRequest, Interval, MonthlyExposureSummary, Observer, ObstacleClass,
    Occlusion, PointVisibility, PreparedScene, ProjectedShadowsOptions, SceneSurfaceSolarResult,
    SkyViewOptions, SkyViewResult, SpatialGridBBox, SpatialGridCell, SpatialGridRequest,
    SpatialGridResult, SunAngles, SurfaceFacetKind, SurfaceFacetSolar, SurfaceSolarRequest,
    TerrainInput, When, annual_exposure_with_climate, annual_exposure_with_prepared,
    evaluate_surface_solar, point_visibility_and_exposure_with_prepared, prepare_scene,
    projected_shadows_from_prepared, projected_shadows_with_options, sky_view_factor,
    spatial_exposure_grid,
};
pub use opensun_shadow_gpu::{
    ComputeBackend, GpuGridBuffers, GpuGridRawOutput, GpuParityReport, GpuParityTolerance,
    SPATIAL_GRID_WGSL, WORKGROUP_SIZE, workgroup_count_1d,
};

#[cfg(test)]
mod tests {
    use super::*;
    use opensun_data_model::{
        BuildingCandidate, CrossRef, DataQualityLevel, DataSourceRef, Footprint, HeightMethod,
        HeightResult, SceneOrigin, data_quality,
    };
    use serde_json::json;

    fn square_footprint(lon0: f64, lat0: f64, d: f64) -> Footprint {
        Footprint::Polygon(vec![vec![
            vec![lon0, lat0],
            vec![lon0 + d, lat0],
            vec![lon0 + d, lat0 + d],
            vec![lon0, lat0 + d],
            vec![lon0, lat0],
        ]])
    }

    #[test]
    fn conflate_merges_cross_ref_and_records_height_conflict() {
        let origin = SceneOrigin {
            lon: 11.5756,
            lat: 48.1372,
        };
        let osm_src = DataSourceRef::new("osm", Some("way/100".to_string()));
        let ov_src = DataSourceRef::new("overture", Some("gers-1".to_string()));

        let osm_c = BuildingCandidate {
            candidate_id: "osm:way/100".to_string(),
            footprint: square_footprint(11.5756, 48.1372, 0.0001),
            footprint_quality: data_quality(
                DataQualityLevel::Explicit,
                osm_src.clone(),
                vec![],
                vec![],
            ),
            base_height: 0.0,
            height: Some(HeightResult {
                value: 12.0,
                method: HeightMethod::ExplicitTag,
                quality: data_quality(DataQualityLevel::Explicit, osm_src.clone(), vec![], vec![]),
            }),
            roof: None,
            source: osm_src,
            cross_refs: vec![],
            is_part: false,
        };

        let ov_c = BuildingCandidate {
            candidate_id: "overture:gers-1".to_string(),
            footprint: square_footprint(11.5756, 48.1372, 0.0001),
            footprint_quality: data_quality(
                DataQualityLevel::Explicit,
                ov_src.clone(),
                vec![],
                vec![],
            ),
            base_height: 0.0,
            height: Some(HeightResult {
                value: 18.0,
                method: HeightMethod::ExplicitTag,
                quality: data_quality(DataQualityLevel::Explicit, ov_src.clone(), vec![], vec![]),
            }),
            roof: None,
            source: ov_src,
            cross_refs: vec![CrossRef {
                provider: "osm".to_string(),
                source_id: "way/100".to_string(),
            }],
            is_part: false,
        };

        let r1 = conflate_buildings(
            origin,
            &[osm_c.clone(), ov_c.clone()],
            &ConflateOptions::default(),
        );
        let r2 = conflate_buildings(origin, &[ov_c, osm_c], &ConflateOptions::default());
        assert_eq!(r1, r2, "conflation must be permutation-invariant");
        assert_eq!(r1.buildings.len(), 1);
        assert_eq!(r1.metrics.cross_reference_matches, 1);
        assert_eq!(r1.metrics.conflicts, 1);
        // Trust order ["cityjson", "overture", "osm"] picks Overture 18 m over OSM 12 m at equal ExplicitTag rank.
        assert_eq!(r1.buildings[0].roof_height, 18.0);
    }

    #[test]
    fn import_provider_json_handles_overture_and_merges_with_existing_osm() {
        let osm_json = json!({
            "elements": [
                { "type": "node", "id": 1, "lon": 11.5756, "lat": 48.1372 },
                { "type": "node", "id": 2, "lon": 11.5758, "lat": 48.1372 },
                { "type": "node", "id": 3, "lon": 11.5758, "lat": 48.1374 },
                { "type": "node", "id": 4, "lon": 11.5756, "lat": 48.1374 },
                { "type": "way", "id": 10, "nodes": [1, 2, 3, 4, 1], "tags": { "building": "yes" } }
            ]
        })
        .to_string();
        let fallback = SceneOrigin { lon: 0.0, lat: 0.0 };
        let clock = ZeroClock;
        let osm_loaded = import_provider_json(&osm_json, fallback, None, &clock).unwrap();
        assert_eq!(osm_loaded.building_count, 1);
        assert_eq!(osm_loaded.scene.buildings[0].roof_height, 8.0); // fallback default

        let overture_fc = json!({
            "type": "FeatureCollection",
            "features": [{
                "type": "Feature",
                "id": "ov-10",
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
                    "height": 21.0,
                    "sources": [{ "dataset": "OpenStreetMap", "record_id": "w10" }]
                }
            }]
        })
        .to_string();

        let merged =
            import_provider_json(&overture_fc, fallback, Some(&osm_loaded), &clock).unwrap();
        assert_eq!(merged.building_count, 1);
        assert_eq!(merged.scene.buildings[0].roof_height, 21.0); // upgraded from fallback 8m to explicit 21m!

        let pt = analyze_point(
            &PointAnalysisRequest {
                loaded: &merged,
                lon: 11.5757,
                lat: 48.1375,
                observer_height_metres: Some(1.6),
                timestamp: 1_782_036_000_000.0, // 2026-06-21T10:00Z
                interval_minutes: Some(15.0),
                surface: None,
                linke_turbidity: None,
            },
            &clock,
        )
        .unwrap();
        assert!(pt.exposure.direct_sun_hours > 0.0);
        assert!(pt.exposure.direct_irradiation_wh_per_m2 > 0.0);

        let ann = analyze_annual(
            &AnnualAnalysisRequest {
                loaded: &merged,
                lon: 11.5757,
                lat: 48.1375,
                year: 2026,
                observer_height_metres: Some(1.6),
                interval_minutes: Some(30.0),
                mode: Some(AnnualSamplingMode::MonthlyRepresentative),
                surface: None,
                linke_turbidity: None,
            },
            &clock,
        )
        .unwrap();
        assert_eq!(ann.annual.months.len(), 12);
        assert!(ann.annual.annual_direct_sun_hours > 100.0);
    }

    #[test]
    fn conflate_clears_3d_roof_faces_on_height_owner_mismatch() {
        use opensun_data_model::{RoofResult, RoofShape};

        let origin = SceneOrigin {
            lon: 11.5756,
            lat: 48.1372,
        };
        let fp = Footprint::Polygon(vec![vec![
            vec![11.5756, 48.1372],
            vec![11.5758, 48.1372],
            vec![11.5758, 48.1374],
            vec![11.5756, 48.1374],
            vec![11.5756, 48.1372],
        ]]);

        // Candidate A owns the authoritative footprint + 3D roof faces, but lacks height;
        // Candidate B supplies the height (`ExplicitTag` 14 m). Because `height_owner != winner`,
        // `faces_3d` must be cleared so eaves curtains do not misalign with Candidate A's roof faces.
        let src_a = DataSourceRef {
            provider: "cityjson".to_string(),
            source_id: Some("b-a".to_string()),
            dataset: None,
            version: None,
        };
        let cand_a = BuildingCandidate {
            candidate_id: "cityjson:b-a".to_string(),
            footprint: fp.clone(),
            footprint_quality: data_quality(
                DataQualityLevel::Authoritative,
                src_a.clone(),
                vec![],
                vec![],
            ),
            base_height: 0.0,
            height: None,
            roof: Some(RoofResult {
                shape: RoofShape::Gabled,
                ridge_height: Some(12.0),
                quality: data_quality(
                    DataQualityLevel::Authoritative,
                    src_a.clone(),
                    vec![],
                    vec![],
                ),
                faces_3d: vec![vec![vec![
                    vec![11.5756, 48.1372, 8.0],
                    vec![11.5758, 48.1372, 8.0],
                    vec![11.5758, 48.1373, 12.0],
                    vec![11.5756, 48.1372, 8.0],
                ]]],
            }),
            source: src_a,
            cross_refs: vec![CrossRef {
                provider: "osm".to_string(),
                source_id: "way/55".to_string(),
            }],
            is_part: false,
        };

        let src_b = DataSourceRef {
            provider: "osm".to_string(),
            source_id: Some("way/55".to_string()),
            dataset: None,
            version: None,
        };
        let cand_b = BuildingCandidate {
            candidate_id: "osm:way/55".to_string(),
            footprint: fp,
            footprint_quality: data_quality(
                DataQualityLevel::Explicit,
                src_b.clone(),
                vec![],
                vec![],
            ),
            base_height: 0.0,
            height: Some(HeightResult {
                value: 14.0,
                method: HeightMethod::ExplicitTag,
                quality: data_quality(DataQualityLevel::Explicit, src_b.clone(), vec![], vec![]),
            }),
            roof: None,
            source: src_b,
            cross_refs: vec![],
            is_part: false,
        };

        let res = conflate_buildings(origin, &[cand_a, cand_b], &ConflateOptions::default());
        assert_eq!(res.buildings.len(), 1);
        let merged = &res.buildings[0];
        assert_eq!(merged.id, "cityjson:b-a");
        assert_eq!(merged.roof_height, 14.0);
        assert!(merged.roof.as_ref().unwrap().faces_3d.is_empty());
    }
}
