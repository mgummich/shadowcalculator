//! Deterministic multi-provider urban conflation, 3D LoD2 shadow, DEM horizon, annual PV yield,
//! and parity-gated WebGPU spatial grid benchmark (`harness = false`, zero external dependencies).
//!
//! Run full urban scale:
//!   `cargo bench -p opensun-analysis --bench urban_workloads`
//! Run fast CI smoke check:
//!   `cargo bench -p opensun-analysis --bench urban_workloads -- --smoke`

use opensun_analysis::{
    ConflateOptions, EmulatorGpuExecutor, PointAnalysisRequest, ProjectedShadowsOptions,
    SpatialGridAnalysisRequest, ZeroClock, analyze_point, analyze_point_with_prepared,
    analyze_spatial_grid, bbox_around, conflate_buildings, import_provider_json, prepare_scene,
    projected_shadows_from_prepared, projected_shadows_with_options,
};
use opensun_data_model::{
    BuildingCandidate, CrossRef, DataQualityLevel, DataSourceRef, Footprint, HeightMethod,
    HeightResult, RoofResult, RoofShape, SceneOrigin, data_quality,
};
use opensun_geometry::{LonLatDeg, Vec2, enu_to_lon_lat};
use opensun_shadow_cpu::{
    AnnualExposureRequest, AnnualSamplingMode, Observer, TerrainInput, When, annual_exposure,
};
use opensun_solar::SurfaceOrientation;
use opensun_terrain::{DemTile, ElevationGrid, lon_lat_to_tile, tile_key};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Instant;

struct WorkloadScale {
    rows: i32,
    cols: i32,
    grid_dim: usize,
    slider_frames: u32,
    annual_mode: AnnualSamplingMode,
}

fn poll_ready<F: Future>(future: F) -> F::Output {
    let mut cx = Context::from_waker(Waker::noop());
    match pin!(future).poll(&mut cx) {
        Poll::Ready(val) => val,
        Poll::Pending => {
            panic!("synchronous emulator executor unexpectedly returned Poll::Pending")
        }
    }
}

fn build_synthetic_candidates(
    origin_ll: LonLatDeg,
    scale: &WorkloadScale,
) -> Vec<BuildingCandidate> {
    let block_count = (scale.rows * scale.cols) as usize;
    let mut candidates = Vec::with_capacity(block_count * 3);
    let half_cols = scale.cols / 2;
    let half_rows = scale.rows / 2;

    for row in 0..scale.rows {
        for col in 0..scale.cols {
            let idx = (row * scale.cols + col) as usize;
            let center_e = f64::from(col - half_cols) * 28.0;
            let center_n = f64::from(row - half_rows) * 28.0;
            let corners = [
                enu_to_lon_lat(
                    origin_ll,
                    Vec2 {
                        e: center_e - 7.0,
                        n: center_n - 6.0,
                    },
                ),
                enu_to_lon_lat(
                    origin_ll,
                    Vec2 {
                        e: center_e + 7.0,
                        n: center_n - 6.0,
                    },
                ),
                enu_to_lon_lat(
                    origin_ll,
                    Vec2 {
                        e: center_e + 7.0,
                        n: center_n + 6.0,
                    },
                ),
                enu_to_lon_lat(
                    origin_ll,
                    Vec2 {
                        e: center_e - 7.0,
                        n: center_n + 6.0,
                    },
                ),
            ];
            let ring = vec![
                vec![corners[0].lon, corners[0].lat],
                vec![corners[1].lon, corners[1].lat],
                vec![corners[2].lon, corners[2].lat],
                vec![corners[3].lon, corners[3].lat],
                vec![corners[0].lon, corners[0].lat],
            ];
            let eaves_height = 9.0 + f64::from((row + col).rem_euclid(5)) * 3.0;

            // Provider 1: CityJSON surveyed (with 3D gabled roof faces on every 3rd building)
            let cityjson_source = DataSourceRef::new("cityjson", Some(format!("cj-{idx}")));
            let roof = if idx % 3 == 0 {
                let ridge_east = enu_to_lon_lat(
                    origin_ll,
                    Vec2 {
                        e: center_e + 7.0,
                        n: center_n,
                    },
                );
                let ridge_west = enu_to_lon_lat(
                    origin_ll,
                    Vec2 {
                        e: center_e - 7.0,
                        n: center_n,
                    },
                );
                let ridge_height = eaves_height + 4.0;
                Some(RoofResult {
                    shape: RoofShape::Gabled,
                    ridge_height: Some(ridge_height),
                    quality: data_quality(
                        DataQualityLevel::Authoritative,
                        cityjson_source.clone(),
                        vec![],
                        vec![],
                    ),
                    faces_3d: vec![
                        vec![vec![
                            vec![corners[0].lon, corners[0].lat, eaves_height],
                            vec![corners[1].lon, corners[1].lat, eaves_height],
                            vec![ridge_east.lon, ridge_east.lat, ridge_height],
                            vec![ridge_west.lon, ridge_west.lat, ridge_height],
                            vec![corners[0].lon, corners[0].lat, eaves_height],
                        ]],
                        vec![vec![
                            vec![corners[2].lon, corners[2].lat, eaves_height],
                            vec![corners[3].lon, corners[3].lat, eaves_height],
                            vec![ridge_west.lon, ridge_west.lat, ridge_height],
                            vec![ridge_east.lon, ridge_east.lat, ridge_height],
                            vec![corners[2].lon, corners[2].lat, eaves_height],
                        ]],
                    ],
                })
            } else {
                None
            };
            candidates.push(BuildingCandidate {
                candidate_id: format!("cityjson:cj-{idx}"),
                footprint: Footprint::Polygon(vec![ring.clone()]),
                footprint_quality: data_quality(
                    DataQualityLevel::Authoritative,
                    cityjson_source.clone(),
                    vec![],
                    vec![],
                ),
                base_height: 0.0,
                height: Some(HeightResult {
                    value: eaves_height,
                    method: HeightMethod::AuthoritativeLod,
                    quality: data_quality(
                        DataQualityLevel::Authoritative,
                        cityjson_source.clone(),
                        vec![],
                        vec![],
                    ),
                }),
                roof,
                source: cityjson_source,
                cross_refs: vec![],
                is_part: false,
            });

            // Provider 2: Overture (overlapping footprint + OSM cross-reference)
            let overture_source = DataSourceRef::new("overture", Some(format!("gers-{idx}")));
            candidates.push(BuildingCandidate {
                candidate_id: format!("overture:gers-{idx}"),
                footprint: Footprint::Polygon(vec![ring.clone()]),
                footprint_quality: data_quality(
                    DataQualityLevel::Derived,
                    overture_source.clone(),
                    vec![],
                    vec![],
                ),
                base_height: 0.0,
                height: Some(HeightResult {
                    value: eaves_height - 1.5,
                    method: HeightMethod::Levels,
                    quality: data_quality(
                        DataQualityLevel::Inferred,
                        overture_source.clone(),
                        vec![],
                        vec![],
                    ),
                }),
                roof: None,
                source: overture_source,
                cross_refs: vec![CrossRef {
                    provider: "osm".to_string(),
                    source_id: format!("way/{idx}"),
                }],
                is_part: false,
            });

            // Provider 3: OpenStreetMap footprint without height tag
            let osm_source = DataSourceRef::new("osm", Some(format!("way/{idx}")));
            candidates.push(BuildingCandidate {
                candidate_id: format!("osm:way/{idx}"),
                footprint: Footprint::Polygon(vec![ring]),
                footprint_quality: data_quality(
                    DataQualityLevel::Explicit,
                    osm_source.clone(),
                    vec![],
                    vec![],
                ),
                base_height: 0.0,
                height: None,
                roof: None,
                source: osm_source,
                cross_refs: vec![],
                is_part: false,
            });
        }
    }
    candidates
}

fn build_dem_terrain(origin: SceneOrigin) -> TerrainInput {
    let home = lon_lat_to_tile(origin.lon, origin.lat, 14);
    let mut tiles = BTreeMap::new();
    for dy in -1..=1_i64 {
        for dx in -1..=1_i64 {
            let mut heights = Vec::with_capacity(256 * 256);
            for py in 0..256_u32 {
                for px in 0..256_u32 {
                    heights.push(515.0 + 0.15 * (px as f32) + 0.10 * (py as f32));
                }
            }
            tiles.insert(
                tile_key(home.x + dx, home.y + dy),
                DemTile {
                    width: 256,
                    height: 256,
                    heights,
                },
            );
        }
    }
    TerrainInput {
        grid: ElevationGrid {
            zoom: 14,
            tile_size: 256,
            tiles,
        },
        step_metres: Some(30.0),
        max_distance_metres: Some(1_500.0),
    }
}

fn main() {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let scale = if smoke {
        WorkloadScale {
            rows: 3,
            cols: 4,
            grid_dim: 4,
            slider_frames: 6,
            annual_mode: AnnualSamplingMode::MonthlyRepresentative,
        }
    } else {
        WorkloadScale {
            rows: 15,
            cols: 20,
            grid_dim: 16,
            slider_frames: 60,
            annual_mode: AnnualSamplingMode::FullYear,
        }
    };

    let expected_buildings = (scale.rows * scale.cols) as usize;
    let origin = SceneOrigin {
        lon: 11.5756,
        lat: 48.1372,
    };
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    let candidates = build_synthetic_candidates(origin_ll, &scale);

    // 1. Multi-provider sweep-line union-find conflation
    let t0 = Instant::now();
    let conflated = conflate_buildings(origin, &candidates, &ConflateOptions::default());
    let conflate_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(conflated.buildings.len(), expected_buildings);

    let mut loaded = import_provider_json(
        r#"{"type":"FeatureCollection","features":[]}"#,
        origin,
        None,
        &ZeroClock,
    )
    .expect("empty feature collection import");
    loaded.scene.origin = origin;
    loaded.scene.buildings = conflated.buildings;
    loaded.building_count = expected_buildings;
    loaded.terrain = Some(build_dem_terrain(origin));

    let south_35 = SurfaceOrientation {
        tilt_rad: 35.0 * PI / 180.0,
        azimuth_rad: PI,
    };
    let plaza_ll = enu_to_lon_lat(origin_ll, Vec2 { e: 14.0, n: 14.0 });
    let noon_ts_ms = 1_782_043_200_000.0; // 2026-06-21T12:00:00Z

    // 2. Single-point cold analysis (daily exposure + 324-ray SVF + DEM horizon)
    let t1 = Instant::now();
    let point = analyze_point(
        &PointAnalysisRequest {
            loaded: &loaded,
            lon: plaza_ll.lon,
            lat: plaza_ll.lat,
            observer_height_metres: Some(1.6),
            timestamp: noon_ts_ms,
            interval_minutes: Some(5.0),
            surface: Some(south_35),
            linke_turbidity: None,
        },
        &ZeroClock,
    )
    .expect("point analysis");
    let point_ms = t1.elapsed().as_secs_f64() * 1000.0;

    // 3. Annual exposure & PVWatts v5 specific yield
    let t2 = Instant::now();
    let annual = annual_exposure(
        &loaded.scene,
        &AnnualExposureRequest {
            observer: Observer {
                lon: plaza_ll.lon,
                lat: plaza_ll.lat,
                height_above_ground: 1.6,
                surface: Some(south_35),
                linke_turbidity: None,
            },
            year: 2026,
            interval_minutes: 15.0,
            mode: scale.annual_mode,
        },
        None,
    )
    .expect("annual exposure");
    let annual_ms = t2.elapsed().as_secs_f64() * 1000.0;

    // 4. 2D spatial heatmap grid with WGSL emulator parity verification
    let t3 = Instant::now();
    let grid = poll_ready(analyze_spatial_grid(
        &SpatialGridAnalysisRequest {
            loaded: &loaded,
            bbox: bbox_around(origin.lon, origin.lat, 80.0),
            cols: Some(scale.grid_dim),
            rows: Some(scale.grid_dim),
            observer_height_metres: Some(1.6),
            timestamp: noon_ts_ms,
            interval_minutes: Some(15.0),
            surface: Some(south_35),
            linke_turbidity: None,
        },
        Some(&EmulatorGpuExecutor),
        &ZeroClock,
    ))
    .expect("spatial grid");
    let grid_ms = t3.elapsed().as_secs_f64() * 1000.0;

    // 5. Cold planar shadow projection across slider frames
    let t4 = Instant::now();
    let mut total_shadow_obstacles = 0usize;
    for step in 0..scale.slider_frames {
        let frame_ts = noon_ts_ms - 6.0 * 3_600_000.0 + f64::from(step) * 12.0 * 60_000.0;
        let shadows = projected_shadows_with_options(
            &loaded.scene,
            When::Timestamp(frame_ts),
            ProjectedShadowsOptions::default(),
        )
        .expect("cold shadow projection");
        total_shadow_obstacles += shadows.shadows.len();
    }
    let shadows_ms = t4.elapsed().as_secs_f64() * 1000.0;

    // 6. Stateless PreparedScene reuse across slider frames
    let prepared_dem =
        prepare_scene(&loaded.scene, loaded.terrain.as_ref()).expect("prepare_scene");
    let t5 = Instant::now();
    let mut sunny_frames = 0usize;
    for step in 0..scale.slider_frames {
        let frame_ts = noon_ts_ms - 6.0 * 3_600_000.0 + f64::from(step) * 12.0 * 60_000.0;
        let shadows = projected_shadows_from_prepared(
            loaded.scene.origin,
            &prepared_dem,
            When::Timestamp(frame_ts),
            ProjectedShadowsOptions::default(),
        )
        .expect("prepared shadow projection");
        let updated = analyze_point_with_prepared(
            &PointAnalysisRequest {
                loaded: &loaded,
                lon: plaza_ll.lon,
                lat: plaza_ll.lat,
                observer_height_metres: Some(1.6),
                timestamp: frame_ts,
                interval_minutes: Some(5.0),
                surface: Some(south_35),
                linke_turbidity: None,
            },
            Some(&prepared_dem),
            &ZeroClock,
        )
        .expect("prepared point analysis");
        if updated.visibility.sunny && !shadows.shadows.is_empty() {
            sunny_frames += 1;
        }
    }
    let prepared_slider_ms = t5.elapsed().as_secs_f64() * 1000.0;

    println!(
        "BENCH_RESULTS (buildings={expected_buildings}, smoke={smoke}) | conflate={conflate_ms:.2}ms (matches={}) | analyze_point_dem={point_ms:.2}ms (sun_h={:.6}, gti_wh={:.6}, svf={:.6}) | annual={annual_ms:.2}ms (sun_h={:.6}, pv_kwh={:.6}) | spatial_grid_{}x{}_dem={grid_ms:.2}ms (mean_h={:.6}, backend={}) | shadows_{}f={shadows_ms:.2}ms (obs={total_shadow_obstacles}) | prepared_slider_{}f={prepared_slider_ms:.2}ms (sunny={sunny_frames})",
        conflated.metrics.geometry_matches + conflated.metrics.cross_reference_matches,
        point.exposure.direct_sun_hours,
        point.exposure.global_irradiation_wh_per_m2,
        point.exposure.sky_view_factor,
        annual.annual_direct_sun_hours,
        annual.annual_specific_pv_yield_kwh_per_kwp,
        scale.grid_dim,
        scale.grid_dim,
        grid.grid.mean_direct_sun_hours,
        grid.backend.as_str(),
        scale.slider_frames,
        scale.slider_frames,
    );
}
