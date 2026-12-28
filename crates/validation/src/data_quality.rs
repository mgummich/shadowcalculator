//! Phase 2 data-quality, provenance, conflict-recording, fallback, and outage validation suites (`DQ-01..DQ-12`).

use crate::fixtures::{
    DQ_ORIGIN, block_on_ready, dq_candidate, dq_height, dq_quality, dq_rect, osm_node,
    osm_square_way_elements, overpass_doc,
};
use opensun_analysis::{
    AnalysisBBox, ConflateOptions, OVERTURE_LABEL, SceneLoadOptions, SourceKind, SourceStatus,
    ZeroClock, conflate_buildings, load_scene,
};
use opensun_data_model::{
    ConflictAlternative, ConflictField, DataQualityIssue, DataQualityLevel, DataSourceRef,
    HeightMethod, HeightQuality, LeafType, RoofShape, TerrainModel,
};
use opensun_provider_cityjson::{CityJsonParseOptions, parse_cityjson};
use opensun_provider_osm::{
    DEFAULT_ENDPOINT, OsmParseOptions, OverpassFetchError, OverpassRawResponse, OverpassTransport,
    parse_overpass_candidates,
};
use opensun_terrain::{
    DecodedImage, DemBBox, DemEncoding, DemSource, DemTileFetchError, DemTileTransport,
    LoadElevationGridOptions, dem_resolution_metres, load_elevation_grid,
    load_elevation_grid_with_fallback, mapbox_terrain_rgb_source, terrarium_source,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::f64::consts::PI;

// ---------------------------------------------------------------------------
// DQ-01 — OSM explicit height tag
// ---------------------------------------------------------------------------

#[test]
fn dq01_osm_explicit_height_tag() {
    let raw = overpass_doc(osm_square_way_elements(
        1,
        &[("building", "yes"), ("height", "12")],
    ));
    let parsed = parse_overpass_candidates(&raw, &OsmParseOptions::default()).expect("DQ-01 parse");
    assert_eq!(parsed.candidates.len(), 1);
    let c = &parsed.candidates[0];
    let h = c.height.as_ref().expect("explicit height present");
    assert_eq!(h.value, 12.0);
    assert_eq!(h.method, HeightMethod::ExplicitTag);
    assert_eq!(h.quality.level, DataQualityLevel::Explicit);
    assert!(h.quality.issues.is_empty());
    assert_eq!(
        h.quality.sources,
        vec![DataSourceRef::new("osm", Some("way/1".to_string()))]
    );

    let r = conflate_buildings(DQ_ORIGIN, &parsed.candidates, &ConflateOptions::default());
    assert_eq!(r.buildings.len(), 1);
    let b = &r.buildings[0];
    assert_eq!(b.roof_height, 12.0);
    assert_eq!(b.height_method, Some(HeightMethod::ExplicitTag));
    let q = b.quality.as_ref().expect("building quality");
    assert_eq!(q.height.level, DataQualityLevel::Explicit);
    assert!(q.height.issues.is_empty());
    assert_eq!(
        b.merged_from,
        Some(vec![DataSourceRef::new("osm", Some("way/1".to_string()))])
    );
    assert_eq!(b.source.provider, "osm");
    assert!(b.conflicts.is_none());
}

// ---------------------------------------------------------------------------
// DQ-02 — OSM building:levels derived height
// ---------------------------------------------------------------------------

#[test]
fn dq02_osm_building_levels_derived_height() {
    let raw = overpass_doc(osm_square_way_elements(
        2,
        &[("building", "yes"), ("building:levels", "4")],
    ));
    let parsed = parse_overpass_candidates(&raw, &OsmParseOptions::default()).expect("DQ-02 parse");
    let c = &parsed.candidates[0];
    let h = c.height.as_ref().expect("levels height present");
    assert_eq!(h.value, 12.0);
    assert_eq!(h.method, HeightMethod::Levels);
    assert_eq!(h.quality.level, DataQualityLevel::Derived);
    assert_eq!(
        h.quality.assumptions,
        vec!["3 m per storey (building:levels=4)".to_string()]
    );

    let r = conflate_buildings(DQ_ORIGIN, &parsed.candidates, &ConflateOptions::default());
    let b = &r.buildings[0];
    assert_eq!(b.roof_height, 12.0);
    assert_eq!(b.height_method, Some(HeightMethod::Levels));
    let q = b.quality.as_ref().expect("building quality");
    assert_eq!(q.height.level, DataQualityLevel::Derived);
    assert!(q.height.assumptions[0].contains("3 m per storey"));
    assert_eq!(
        b.merged_from,
        Some(vec![DataSourceRef::new("osm", Some("way/2".to_string()))])
    );
    assert!(b.conflicts.is_none());
}

// ---------------------------------------------------------------------------
// DQ-03 — OSM no height info: fallback applied once at selection
// ---------------------------------------------------------------------------

#[test]
fn dq03_osm_fallback_applied_once_at_selection() {
    let raw = overpass_doc(osm_square_way_elements(3, &[("building", "yes")]));
    let parsed = parse_overpass_candidates(&raw, &OsmParseOptions::default()).expect("DQ-03 parse");
    let c = &parsed.candidates[0];
    assert!(c.height.is_none());

    let r = conflate_buildings(DQ_ORIGIN, &parsed.candidates, &ConflateOptions::default());
    assert_eq!(r.buildings.len(), 1);
    assert_eq!(r.metrics.candidate_count, 1);
    let b = &r.buildings[0];
    assert_eq!(b.roof_height, 8.0);
    assert_eq!(b.height_method, Some(HeightMethod::FallbackConstant));
    assert_eq!(b.height_quality, HeightQuality::Default);
    let q = b.quality.as_ref().expect("building quality");
    assert_eq!(q.height.level, DataQualityLevel::Default);
    assert!(q.height.issues.contains(&DataQualityIssue::DefaultHeight));
    assert!(q.height.issues.contains(&DataQualityIssue::MissingHeight));
    assert!(q.height.assumptions[0].contains("8 m default"));
    assert_eq!(
        b.merged_from,
        Some(vec![DataSourceRef::new("osm", Some("way/3".to_string()))])
    );
    assert!(b.conflicts.is_none());
}

// ---------------------------------------------------------------------------
// DQ-04 — cross-provider merge, better method wins height
// ---------------------------------------------------------------------------

#[test]
fn dq04_cross_provider_merge_better_method_wins_height() {
    let mut osm = dq_candidate("osm", "way/40", dq_rect(0.0, 0.0, 20.0, 12.0));
    osm.height = Some(dq_height(9.0, HeightMethod::Levels, "osm", "way/40"));

    let mut overture = dq_candidate("overture", "ov-40", dq_rect(0.3, 0.2, 20.2, 12.1));
    overture.height = Some(dq_height(
        9.5,
        HeightMethod::ExplicitTag,
        "overture",
        "ov-40",
    ));

    let forward = conflate_buildings(
        DQ_ORIGIN,
        &[osm.clone(), overture.clone()],
        &ConflateOptions::default(),
    );
    let backward = conflate_buildings(
        DQ_ORIGIN,
        &[overture, osm],
        &ConflateOptions::default(),
    );
    assert_eq!(
        serde_json::to_string(&backward).unwrap(),
        serde_json::to_string(&forward).unwrap()
    );

    assert_eq!(forward.buildings.len(), 1);
    let b = &forward.buildings[0];
    assert_eq!(b.roof_height, 9.5);
    assert_eq!(b.height_method, Some(HeightMethod::ExplicitTag));
    assert_eq!(
        b.quality.as_ref().unwrap().height.level,
        DataQualityLevel::Explicit
    );
    assert_eq!(
        b.merged_from,
        Some(vec![
            DataSourceRef::new("osm", Some("way/40".to_string())),
            DataSourceRef::new("overture", Some("ov-40".to_string())),
        ])
    );
    assert!(b.conflicts.is_none());
}

// ---------------------------------------------------------------------------
// DQ-05 — footprint conflict: better quality wins, alternative recorded
// ---------------------------------------------------------------------------

#[test]
fn dq05_footprint_conflict_better_quality_wins_and_records_alternative() {
    let mut authoritative = dq_candidate("cityjson", "B5", dq_rect(0.0, 0.0, 20.0, 12.0));
    authoritative.footprint_quality = dq_quality(DataQualityLevel::Authoritative, "cityjson", "B5");
    let explicit = dq_candidate("osm", "way/50", dq_rect(1.5, 1.5, 21.5, 13.5));

    let forward = conflate_buildings(
        DQ_ORIGIN,
        &[authoritative.clone(), explicit.clone()],
        &ConflateOptions::default(),
    );
    let backward = conflate_buildings(
        DQ_ORIGIN,
        &[explicit, authoritative],
        &ConflateOptions::default(),
    );
    assert_eq!(
        serde_json::to_string(&backward).unwrap(),
        serde_json::to_string(&forward).unwrap()
    );

    assert_eq!(forward.buildings.len(), 1);
    let b = &forward.buildings[0];
    assert_eq!(b.id, "cityjson:B5");
    assert_eq!(
        b.quality.as_ref().unwrap().footprint.level,
        DataQualityLevel::Authoritative
    );
    let conflicts = b.conflicts.as_ref().expect("footprint conflict recorded");
    let conflict = conflicts
        .iter()
        .find(|c| c.field == ConflictField::Footprint)
        .expect("footprint conflict entry");
    assert_eq!(
        conflict.selected,
        DataSourceRef::new("cityjson", Some("B5".to_string()))
    );
    assert_eq!(conflict.alternatives.len(), 1);
    assert_eq!(
        conflict.alternatives[0].source,
        DataSourceRef::new("osm", Some("way/50".to_string()))
    );
    assert_eq!(
        b.merged_from,
        Some(vec![
            DataSourceRef::new("cityjson", Some("B5".to_string())),
            DataSourceRef::new("osm", Some("way/50".to_string())),
        ])
    );
}

// ---------------------------------------------------------------------------
// DQ-06 — height conflict: deterministic policy, never averaged
// ---------------------------------------------------------------------------

#[test]
fn dq06_height_conflict_deterministic_policy_not_averaged() {
    let mut osm = dq_candidate("osm", "way/60", dq_rect(0.0, 0.0, 20.0, 12.0));
    osm.height = Some(dq_height(12.0, HeightMethod::ExplicitTag, "osm", "way/60"));

    let mut overture = dq_candidate("overture", "ov-60", dq_rect(0.2, 0.1, 20.1, 12.1));
    overture.height = Some(dq_height(
        30.0,
        HeightMethod::ExplicitTag,
        "overture",
        "ov-60",
    ));
    let average = (12.0 + 30.0) / 2.0;

    let forward = conflate_buildings(
        DQ_ORIGIN,
        &[osm.clone(), overture.clone()],
        &ConflateOptions::default(),
    );
    let backward = conflate_buildings(
        DQ_ORIGIN,
        &[overture, osm],
        &ConflateOptions::default(),
    );
    assert_eq!(
        serde_json::to_string(&backward).unwrap(),
        serde_json::to_string(&forward).unwrap()
    );

    let b = &forward.buildings[0];
    assert_eq!(b.roof_height, 30.0);
    assert_ne!(b.roof_height, average);
    assert_eq!(b.source.provider, "overture");
    assert!(
        b.quality
            .as_ref()
            .unwrap()
            .height
            .issues
            .contains(&DataQualityIssue::ProviderConflict)
    );
    let conflict = b
        .conflicts
        .as_ref()
        .unwrap()
        .iter()
        .find(|c| c.field == ConflictField::Height)
        .expect("height conflict entry");
    assert!(conflict.reason.contains("NOT averaged"));
    assert_eq!(
        conflict.selected,
        DataSourceRef::new("overture", Some("ov-60".to_string()))
    );
    assert_eq!(
        conflict.alternatives,
        vec![ConflictAlternative {
            source: DataSourceRef::new("osm", Some("way/60".to_string())),
            value: "12 m (explicit-tag)".to_string(),
        }]
    );
}

// ---------------------------------------------------------------------------
// DQ-07 & DQ-08 — CityJSON LoD >= 2 eaves height + pitched-roof metadata
// ---------------------------------------------------------------------------

fn pitched_roof_cityjson_doc() -> Value {
    json!({
        "type": "CityJSON",
        "version": "1.1",
        "CityObjects": {
            "pitched-1": {
                "type": "Building",
                "attributes": { "roofType": "gabled" },
                "geometry": [{
                    "type": "Solid",
                    "lod": "2.2",
                    "boundaries": [[
                        [[0, 1, 2, 3]],
                        [[0, 1, 5, 4]],
                        [[1, 2, 6, 5]],
                        [[2, 3, 7, 6]],
                        [[3, 0, 4, 7]],
                        [[4, 5, 9, 8]],
                        [[6, 7, 8, 9]]
                    ]],
                    "semantics": {
                        "surfaces": [
                            { "type": "GroundSurface" },
                            { "type": "WallSurface" },
                            { "type": "RoofSurface" }
                        ],
                        "values": [[0, 1, 1, 1, 1, 2, 2]]
                    }
                }]
            }
        },
        "vertices": [
            [0, 0, 0],
            [1, 0, 0],
            [1, 1, 0],
            [0, 1, 0],
            [0, 0, 3],
            [1, 0, 3],
            [1, 1, 3],
            [0, 1, 3],
            [1, 0.5, 5],
            [0, 0.5, 5]
        ],
        "transform": {
            "scale": [0.001, 0.001, 1],
            "translate": [0, 0, 0]
        }
    })
}

#[test]
fn dq07_cityjson_lod2_height_from_wall_geometry() {
    let doc = pitched_roof_cityjson_doc();
    let parsed = parse_cityjson(&doc, &CityJsonParseOptions::default()).expect("DQ-07 parse");
    assert_eq!(parsed.candidates.len(), 1);
    let c = &parsed.candidates[0];
    let h = c.height.as_ref().expect("derived LoD2 height");
    assert_eq!(h.value, 3.0);
    assert_eq!(h.method, HeightMethod::AuthoritativeLod);
    assert_eq!(h.quality.level, DataQualityLevel::Authoritative);

    let expected_src = DataSourceRef {
        provider: "cityjson".to_string(),
        source_id: Some("pitched-1".to_string()),
        dataset: None,
        version: Some("1.1".to_string()),
    };
    assert_eq!(h.quality.sources, vec![expected_src.clone()]);
    assert_eq!(c.source, expected_src);

    let r = conflate_buildings(DQ_ORIGIN, &parsed.candidates, &ConflateOptions::default());
    let b = &r.buildings[0];
    assert_eq!(b.roof_height, 3.0);
    assert_eq!(b.height_method, Some(HeightMethod::AuthoritativeLod));
    assert_eq!(b.height_quality, HeightQuality::Surveyed);
    assert_eq!(
        b.quality.as_ref().unwrap().height.level,
        DataQualityLevel::Authoritative
    );
    assert_eq!(b.merged_from, Some(vec![expected_src]));
    assert!(b.conflicts.is_none());
}

#[test]
fn dq08_cityjson_pitched_roof_ridge_recorded_prism_stays_flat_at_eaves() {
    let doc = pitched_roof_cityjson_doc();
    let parsed = parse_cityjson(&doc, &CityJsonParseOptions::default()).expect("DQ-08 parse");
    let c = &parsed.candidates[0];
    let roof = c.roof.as_ref().expect("roof result present");
    assert_eq!(roof.shape, RoofShape::Gabled);
    assert_eq!(roof.ridge_height, Some(5.0));
    assert!(roof.ridge_height.unwrap() > c.height.as_ref().unwrap().value);
    assert_eq!(roof.quality.level, DataQualityLevel::Authoritative);
    assert!(roof.quality.issues.is_empty());

    let r = conflate_buildings(DQ_ORIGIN, &parsed.candidates, &ConflateOptions::default());
    let b = &r.buildings[0];
    // Flat-prism extrusion top stays at eaves (3 m), never picking up the 5 m ridge.
    assert_eq!(b.roof_height, 3.0);
    assert_ne!(Some(b.roof_height), b.roof.as_ref().unwrap().ridge_height);
    assert_eq!(b.roof.as_ref().unwrap().ridge_height, Some(5.0));
    assert_eq!(
        b.quality.as_ref().unwrap().roof.as_ref().unwrap().level,
        DataQualityLevel::Authoritative
    );
}

// ---------------------------------------------------------------------------
// DQ-09 — terrain fallback across DEM sources
// ---------------------------------------------------------------------------

struct FallbackDemTransport {
    tile_size: u32,
}

impl DemTileTransport for FallbackDemTransport {
    async fn fetch_and_decode(
        &self,
        url: &str,
        _timeout_ms: u64,
    ) -> Result<DecodedImage, DemTileFetchError> {
        if url.starts_with("https://dem-primary.invalid/") {
            return Err(DemTileFetchError::Http {
                status: 500,
                excerpt: "primary down".to_string(),
            });
        }
        Ok(DecodedImage {
            width: self.tile_size,
            height: self.tile_size,
            rgba: vec![0_u8; (self.tile_size * self.tile_size * 4) as usize],
        })
    }
}

#[test]
fn dq09_terrain_fallback_names_actual_source_and_records_assumption() {
    const TILE_SIZE: u32 = 4;
    let primary = DemSource {
        id: "primary-dem".to_string(),
        label: "Primary DEM (always down)".to_string(),
        encoding: DemEncoding::Terrarium,
        tile_size: TILE_SIZE,
        max_zoom: 10,
        url_template: "https://dem-primary.invalid/{z}/{x}/{y}.png".to_string(),
        attribution_url: "https://dem-primary.invalid/attribution".to_string(),
        model: TerrainModel::Dtm,
        dataset_id: "primary-dtm".to_string(),
        vertical_datum: None,
        version: None,
        quality: DataQualityLevel::Authoritative,
    };
    let secondary = DemSource {
        id: "secondary-dem".to_string(),
        label: "Secondary DEM (healthy)".to_string(),
        url_template: "https://dem-secondary.invalid/{z}/{x}/{y}.png".to_string(),
        attribution_url: "https://dem-secondary.invalid/attribution".to_string(),
        dataset_id: "secondary-dtm".to_string(),
        quality: DataQualityLevel::Derived,
        ..primary.clone()
    };

    let bbox = DemBBox {
        south: 0.0,
        west: 0.0,
        north: 0.01,
        east: 0.01,
    };
    let opts = LoadElevationGridOptions::new(bbox, 10);
    let transport = FallbackDemTransport {
        tile_size: TILE_SIZE,
    };

    let loaded = block_on_ready(load_elevation_grid_with_fallback(
        &[primary, secondary.clone()],
        &opts,
        &transport,
    ))
    .expect("DQ-09 fallback succeeded");

    assert_eq!(loaded.source.id, "secondary-dem");
    assert_eq!(loaded.terrain_ref.provider, "secondary-dem");
    assert_eq!(loaded.terrain_ref.dataset_id, "secondary-dtm");
    assert!(
        loaded
            .quality
            .assumptions
            .iter()
            .any(|a| a.contains("fallback"))
    );
    assert!(
        loaded
            .quality
            .assumptions
            .iter()
            .any(|a| a.contains("Primary DEM (always down)"))
    );
    assert_eq!(
        loaded.terrain_ref.quality.as_ref().unwrap().assumptions,
        loaded.quality.assumptions
    );
    assert!(loaded.failures.is_empty());

    // Honest default DEM descriptors (model = Unknown, no embedded live Mapbox pk.* token).
    let terrarium = terrarium_source();
    let mapbox = mapbox_terrain_rgb_source();
    assert_eq!(terrarium.model, TerrainModel::Unknown);
    assert_eq!(mapbox.model, TerrainModel::Unknown);
    assert!(!mapbox.url_template.contains("pk."));

    let eq_res = dem_resolution_metres(&terrarium, 14, 0.0);
    let lat60_res = dem_resolution_metres(&terrarium, 14, 60.0);
    assert!((lat60_res / eq_res - (PI / 3.0).cos()).abs() < 1e-6);

    let single = block_on_ready(load_elevation_grid(&secondary, &opts, &transport))
        .expect("single secondary load");
    let fallback_only = block_on_ready(load_elevation_grid_with_fallback(
        std::slice::from_ref(&secondary),
        &opts,
        &transport,
    ))
    .expect("single-item fallback load");
    assert_eq!(
        single.terrain_ref.provider,
        fallback_only.terrain_ref.provider
    );
    assert_eq!(
        single.terrain_ref.resolution_metres,
        fallback_only.terrain_ref.resolution_metres
    );
}

// ---------------------------------------------------------------------------
// DQ-10 — vegetation: explicit tree vs bare natural=tree
// ---------------------------------------------------------------------------

#[test]
fn dq10_vegetation_quality_geometry_and_height_improve_transmission_stays_inferred() {
    let explicit_tree = osm_node(
        100,
        0.0,
        0.0,
        Some(&[
            ("natural", "tree"),
            ("height", "12"),
            ("diameter_crown", "8"),
            ("leaf_type", "broadleaved"),
        ]),
    );
    let bare_tree = osm_node(101, 0.0005, 0.0005, Some(&[("natural", "tree")]));
    let raw = overpass_doc(vec![explicit_tree, bare_tree]);

    let parsed =
        parse_overpass_candidates(&raw, &OsmParseOptions::default()).expect("DQ-10 parse");
    assert_eq!(parsed.vegetation.len(), 2);

    let exp_v = parsed
        .vegetation
        .iter()
        .find(|v| v.id == "node/100")
        .expect("explicit tree");
    assert_eq!(exp_v.top_height, 12.0);
    assert_eq!(exp_v.crown_diameter_metres, Some(8.0));
    assert_eq!(exp_v.leaf_type, Some(LeafType::Broadleaved));
    let exp_q = exp_v.quality.as_ref().expect("explicit veg quality");
    assert_eq!(exp_q.geometry.level, DataQualityLevel::Derived);
    assert!(exp_q.geometry.assumptions[0].contains("4 m"));
    assert!(exp_q.geometry.assumptions[0].contains("from diameter_crown"));
    assert_eq!(exp_q.height.level, DataQualityLevel::Explicit);
    assert!(exp_q.height.issues.is_empty());

    let bare_v = parsed
        .vegetation
        .iter()
        .find(|v| v.id == "node/101")
        .expect("bare tree");
    assert_eq!(bare_v.top_height, 10.0);
    assert_eq!(bare_v.crown_diameter_metres, None);
    assert_eq!(bare_v.leaf_type, Some(LeafType::Unknown));
    let bare_q = bare_v.quality.as_ref().expect("bare veg quality");
    assert_eq!(bare_q.geometry.level, DataQualityLevel::Derived);
    assert!(bare_q.geometry.assumptions[0].contains("3 m"));
    assert!(bare_q.geometry.assumptions[0].contains("default; no diameter_crown tag"));
    assert_eq!(bare_q.height.level, DataQualityLevel::Default);
    assert!(
        bare_q
            .height
            .issues
            .contains(&DataQualityIssue::IncompleteVegetation)
    );

    for v in &parsed.vegetation {
        let tq = &v.quality.as_ref().unwrap().transmission;
        assert_eq!(tq.level, DataQualityLevel::Inferred);
        assert!(
            tq.issues
                .contains(&DataQualityIssue::ApproximateTransmission)
        );
    }
}

// ---------------------------------------------------------------------------
// DQ-11 — adjacent terraced buildings sharing a party wall must NOT merge
// ---------------------------------------------------------------------------

#[test]
fn dq11_adjacent_terraced_footprints_stay_two_buildings() {
    let left = dq_candidate("osm", "way/110", dq_rect(0.0, 0.0, 10.0, 12.0));
    let right = dq_candidate("overture", "ov-111", dq_rect(10.0, 0.0, 20.0, 12.0));

    let forward = conflate_buildings(
        DQ_ORIGIN,
        &[left.clone(), right.clone()],
        &ConflateOptions::default(),
    );
    let backward = conflate_buildings(
        DQ_ORIGIN,
        &[right, left],
        &ConflateOptions::default(),
    );
    assert_eq!(
        serde_json::to_string(&backward).unwrap(),
        serde_json::to_string(&forward).unwrap()
    );

    assert_eq!(forward.buildings.len(), 2);
    assert_eq!(forward.metrics.dedup_matches, 0);
    assert_eq!(forward.metrics.geometry_matches, 0);

    let by_id: BTreeMap<&str, &_> = forward
        .buildings
        .iter()
        .map(|b| (b.id.as_str(), b))
        .collect();
    assert_eq!(
        by_id["osm:way/110"].merged_from,
        Some(vec![DataSourceRef::new("osm", Some("way/110".to_string()))])
    );
    assert_eq!(
        by_id["overture:ov-111"].merged_from,
        Some(vec![DataSourceRef::new(
            "overture",
            Some("ov-111".to_string())
        )])
    );
    assert!(by_id["osm:way/110"].conflicts.is_none());
    assert!(by_id["overture:ov-111"].conflicts.is_none());
}

// ---------------------------------------------------------------------------
// DQ-12 — partial provider outage: Overture fails, OSM retained untouched
// ---------------------------------------------------------------------------

struct FixedOverpassTransport {
    body: String,
}

impl OverpassTransport for FixedOverpassTransport {
    async fn post_overpass(
        &self,
        endpoint: &str,
        _body: &str,
        _timeout_ms: u64,
    ) -> Result<OverpassRawResponse, OverpassFetchError> {
        assert_eq!(endpoint, DEFAULT_ENDPOINT);
        Ok(OverpassRawResponse {
            status: 200,
            retry_after: None,
            text: self.body.clone(),
        })
    }
}

#[test]
fn dq12_partial_provider_outage_retains_healthy_provider_untouched() {
    let raw_doc = overpass_doc(osm_square_way_elements(
        120,
        &[("building", "yes"), ("height", "9")],
    ));
    let overpass = FixedOverpassTransport {
        body: raw_doc.to_string(),
    };
    let malformed_overture = json!({ "not": "a valid overture shape" });
    let mut opts = SceneLoadOptions::new(AnalysisBBox {
        south: 0.0,
        west: 0.0,
        north: 0.002,
        east: 0.002,
    });
    opts.overture_buildings = Some(&malformed_overture);

    let clock = ZeroClock;
    let loaded = block_on_ready(load_scene::<_, FallbackDemTransport>(
        &opts, &overpass, None, &clock,
    ))
    .expect("DQ-12 partial scene load succeeds");

    assert_eq!(loaded.building_count, 1);
    let b = &loaded.scene.buildings[0];
    assert_eq!(b.source.provider, "osm");
    assert_eq!(
        b.merged_from,
        Some(vec![DataSourceRef::new(
            "osm",
            Some("way/120".to_string())
        )])
    );
    assert_eq!(b.height_method, Some(HeightMethod::ExplicitTag));
    let q = b.quality.as_ref().expect("building quality");
    assert_eq!(q.height.level, DataQualityLevel::Explicit);
    assert!(q.height.issues.is_empty());
    assert!(b.conflicts.is_none());

    let overture_source = loaded
        .sources
        .iter()
        .find(|s| s.label == OVERTURE_LABEL)
        .expect("Overture source entry");
    assert_eq!(overture_source.status, SourceStatus::Failed);
    assert!(overture_source.detail.is_some());
    assert!(
        loaded
            .failures
            .iter()
            .any(|f| f.kind_str() == "malformed-input")
    );

    let osm_source = loaded
        .sources
        .iter()
        .find(|s| s.kind == SourceKind::Buildings && s.label != OVERTURE_LABEL)
        .expect("OSM source entry");
    assert_eq!(osm_source.status, SourceStatus::Loaded);

    let mut expected_hq = BTreeMap::new();
    expected_hq.insert("surveyed".to_string(), 0);
    expected_hq.insert("explicit".to_string(), 1);
    expected_hq.insert("derived".to_string(), 0);
    expected_hq.insert("levels".to_string(), 0);
    expected_hq.insert("inferred".to_string(), 0);
    expected_hq.insert("default".to_string(), 0);
    assert_eq!(loaded.height_quality, expected_hq);
}
