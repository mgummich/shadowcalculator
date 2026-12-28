//! Scene orchestration, multi-provider conflation, static import, point & annual analysis (`opensun-analysis`).

pub mod clock;
pub mod conflate;
pub mod footprint_overlap;
pub mod geo;
pub mod point_analysis;
pub mod scene_load;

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
    analyze_annual, analyze_point,
};
pub use scene_load::{
    BUILDINGS_LABEL, BUILDINGS_LICENCE, CITYJSON_LABEL, CITYJSON_LICENCE, CITYJSON_URL,
    LoadedScene, OVERTURE_LABEL, OVERTURE_LICENCE, OVERTURE_URL, SceneLoadOptions, SceneTimingsMs,
    SourceInfo, SourceKind, SourceStatus, import_provider_json, load_scene,
    zero_height_quality_counts,
};

// Re-export shadow-cpu and transport trait types used by UI callers so UI need not couple providers directly.
pub use opensun_provider_osm::{OverpassFetchError, OverpassRawResponse, OverpassTransport};
pub use opensun_shadow_cpu::{
    AnnualExposure, AnnualSamplingMode, CardinalDaySummary, CardinalDays, Exposure,
    ExposureRequest, Interval, MonthlyExposureSummary, Observer, ObstacleClass, Occlusion,
    PointVisibility, SunAngles, TerrainInput, When,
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

        let merged = import_provider_json(&overture_fc, fallback, Some(&osm_loaded), &clock).unwrap();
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
}
