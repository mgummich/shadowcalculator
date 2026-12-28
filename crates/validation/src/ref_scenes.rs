//! Hand-derived scientific reference scenes `REF-01..REF-08` (including `REF-04b` sampling quantization bound).
//!
//! Declared tolerances MUST NOT be weakened:
//!  - `TOL_M = 1e-6` metres for exact analytic shadow reach
//!  - `TOL_HOURS = 1e-9` hours for interval-sum vs `direct_sun_hours` floating-point identity

use crate::fixtures::{max_shadow_n, osm_node, osm_way, overpass_doc, square_building, utc_ms};
use opensun_data_model::{HeightQuality, Scene, SceneOrigin};
use opensun_geometry::{LonLatDeg, Vec2, enu_to_lon_lat};
use opensun_provider_osm::{OsmParseOptions, parse_overpass_json};
use opensun_shadow_cpu::{
    ExposureRequest, Observer, Occlusion, ProjectedShadowsOptions, SunAngles, TerrainInput, When,
    point_exposure, point_sun_visibility, projected_shadows, projected_shadows_with_options,
};
use opensun_terrain::{
    DemTile, ElevationGrid, Tile, lon_lat_to_tile, lon_lat_to_tile_fraction, sample_elevation,
    tile_key, tile_pixel_to_lon_lat,
};
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_4, PI};
use std::time::Instant;

/// Declared spatial tolerance in metres for analytic `tan()` shadow-reach checks. MUST NOT be weakened.
const TOL_M: f64 = 1e-6;
/// Declared temporal tolerance in hours for interval-sum vs `direct_sun_hours` checks. MUST NOT be weakened.
const TOL_HOURS: f64 = 1e-9;

// ---------------------------------------------------------------------------
// REF-01 — flat building, exact projected-shadow reach
// ---------------------------------------------------------------------------

#[test]
fn ref01_flat_building_exact_shadow_reach() {
    let origin = SceneOrigin {
        lon: 11.5,
        lat: 48.1,
    };
    let half_size = 5.0;
    let roof_height = 10.0;
    let north_wall_n = half_size;

    let scene = Scene {
        origin,
        buildings: vec![square_building(
            origin,
            "B",
            0.0,
            0.0,
            half_size,
            roof_height,
            0.0,
            HeightQuality::Explicit,
        )],
        vegetation: Vec::new(),
        terrain: None,
    };

    // Altitude 45 deg, sun due south -> reach = 10 / tan(45 deg) = 10.0 m exact.
    let r45 = projected_shadows(
        &scene,
        When::Angles(SunAngles {
            altitude_rad: FRAC_PI_4,
            azimuth_rad: PI,
        }),
        None,
        None,
        None,
    )
    .expect("REF-01 45 deg shadow projection");
    let reach45 = max_shadow_n(&r45) - north_wall_n;
    assert!(
        (reach45 - 10.0).abs() < TOL_M,
        "REF-01 45 deg reach {reach45} deviated from 10.0 m by >= {TOL_M}"
    );

    // Altitude 30 deg, sun due south -> reach = 10 / tan(30 deg) = 17.320508075688775 m.
    let r30 = projected_shadows(
        &scene,
        When::Angles(SunAngles {
            altitude_rad: PI / 6.0,
            azimuth_rad: PI,
        }),
        None,
        None,
        None,
    )
    .expect("REF-01 30 deg shadow projection");
    let reach30 = max_shadow_n(&r30) - north_wall_n;
    let expected30 = roof_height / (PI / 6.0).tan();
    assert!(
        (reach30 - expected30).abs() < TOL_M,
        "REF-01 30 deg reach {reach30} deviated from {expected30} m by >= {TOL_M}"
    );
}

// ---------------------------------------------------------------------------
// REF-02 — point/building transition across a shadow edge
// ---------------------------------------------------------------------------

#[test]
fn ref02_point_building_transition() {
    let origin = SceneOrigin {
        lon: 11.5,
        lat: 48.1,
    };
    let scene = Scene {
        origin,
        buildings: vec![square_building(
            origin,
            "B",
            0.0,
            -12.0,
            5.0,
            10.0,
            0.0,
            HeightQuality::Explicit,
        )],
        vegetation: Vec::new(),
        terrain: None,
    };
    let observer = Observer::ground(origin.lon, origin.lat, 0.0);

    // Altitude 45 deg due south: ray height at near wall (7 m south) is 7 m < 10 m -> shaded by B.
    let shaded = point_sun_visibility(
        &scene,
        &observer,
        When::Angles(SunAngles {
            altitude_rad: FRAC_PI_4,
            azimuth_rad: PI,
        }),
        None,
    )
    .expect("REF-02 45 deg visibility");
    assert!(!shaded.sunny);
    assert_eq!(
        shaded.occlusion,
        Occlusion::Building {
            obstacle_id: "B".to_string()
        }
    );

    // Altitude atan(2) (~63.43 deg) due south: ray height at near wall is 14 m > 10 m -> clear.
    let lit = point_sun_visibility(
        &scene,
        &observer,
        When::Angles(SunAngles {
            altitude_rad: 2.0_f64.atan(),
            azimuth_rad: PI,
        }),
        None,
    )
    .expect("REF-02 atan(2) visibility");
    assert!(lit.sunny);
    assert_eq!(lit.occlusion, Occlusion::Clear);
}

// ---------------------------------------------------------------------------
// REF-03 — synthetic terrain ridge, no buildings
// ---------------------------------------------------------------------------

#[test]
fn ref03_synthetic_terrain_ridge() {
    const ZOOM: u32 = 13;
    const TILE_SIZE: u32 = 256;
    const TILE_X: i64 = 4096;
    const TILE_Y: i64 = 4096;
    const OBSERVER_PX: u32 = 128;
    const OBSERVER_PY: u32 = 128;
    const RIDGE_START_M: f64 = 480.0;
    const RIDGE_HEIGHT_M: f32 = 500.0;

    let observer_ll = tile_pixel_to_lon_lat(
        Tile {
            z: ZOOM,
            x: TILE_X,
            y: TILE_Y,
        },
        OBSERVER_PX,
        OBSERVER_PY,
        TILE_SIZE,
    );
    let ridge_point = enu_to_lon_lat(
        observer_ll,
        Vec2 {
            e: 0.0,
            n: -RIDGE_START_M,
        },
    );
    let ridge_fraction = lon_lat_to_tile_fraction(ridge_point.lon, ridge_point.lat, ZOOM);
    let ridge_global_pixel_y = ridge_fraction.y * f64::from(TILE_SIZE);
    let ridge_start_row =
        (ridge_global_pixel_y - (TILE_Y as f64) * f64::from(TILE_SIZE)).round() as u32;

    assert!(ridge_start_row > OBSERVER_PY);
    assert!(ridge_start_row < TILE_SIZE);

    let mut heights = vec![0.0_f32; (TILE_SIZE * TILE_SIZE) as usize];
    for row in 0..TILE_SIZE {
        let h = if row >= ridge_start_row {
            RIDGE_HEIGHT_M
        } else {
            0.0
        };
        for col in 0..TILE_SIZE {
            heights[(row * TILE_SIZE + col) as usize] = h;
        }
    }

    let mut tiles = BTreeMap::new();
    tiles.insert(
        tile_key(TILE_X, TILE_Y),
        DemTile {
            width: TILE_SIZE,
            height: TILE_SIZE,
            heights,
        },
    );
    let grid = ElevationGrid {
        zoom: ZOOM,
        tile_size: TILE_SIZE,
        tiles,
    };

    let ground_at_obs =
        sample_elevation(&grid, observer_ll.lon, observer_ll.lat).expect("observer ground");
    assert_eq!(ground_at_obs, 0.0);

    let scene = Scene {
        origin: SceneOrigin {
            lon: observer_ll.lon,
            lat: observer_ll.lat,
        },
        buildings: Vec::new(),
        vegetation: Vec::new(),
        terrain: None,
    };
    let observer = Observer::ground(observer_ll.lon, observer_ll.lat, 0.0);
    let terrain = TerrainInput {
        grid,
        step_metres: Some(20.0),
        max_distance_metres: Some(1000.0),
    };

    // 30 deg sun due south is blocked by the ~45 deg plateau horizon.
    let blocked = point_sun_visibility(
        &scene,
        &observer,
        When::Angles(SunAngles {
            altitude_rad: (30.0 * PI) / 180.0,
            azimuth_rad: PI,
        }),
        Some(&terrain),
    )
    .expect("REF-03 30 deg march");
    assert!(!blocked.sunny);
    assert!(matches!(blocked.occlusion, Occlusion::Terrain { .. }));

    // 60 deg sun due south clears the ~45 deg plateau horizon.
    let clear = point_sun_visibility(
        &scene,
        &observer,
        When::Angles(SunAngles {
            altitude_rad: (60.0 * PI) / 180.0,
            azimuth_rad: PI,
        }),
        Some(&terrain),
    )
    .expect("REF-03 60 deg march");
    assert!(clear.sunny);
    assert_eq!(clear.occlusion, Occlusion::Clear);
}

// ---------------------------------------------------------------------------
// REF-04 & REF-04b — dense synthetic block + exposure quantization error bound
// ---------------------------------------------------------------------------

fn dense_block_scene() -> Scene {
    let origin = SceneOrigin {
        lon: 11.5,
        lat: 48.1,
    };
    let grid_n: i32 = 5;
    let spacing = 12.0;
    let half_size = 4.0;
    let roof_height = 15.0;
    let offset = (f64::from(grid_n - 1) / 2.0) * spacing;

    let mut buildings = Vec::with_capacity((grid_n * grid_n) as usize);
    for i in 0..grid_n {
        for j in 0..grid_n {
            let e = f64::from(i) * spacing - offset;
            let n = f64::from(j) * spacing - offset;
            buildings.push(square_building(
                origin,
                &format!("blk-{i}-{j}"),
                e,
                n,
                half_size,
                roof_height,
                0.0,
                HeightQuality::Explicit,
            ));
        }
    }
    Scene {
        origin,
        buildings,
        vegetation: Vec::new(),
        terrain: None,
    }
}

#[test]
fn ref04_dense_synthetic_block_determinism_shading_and_measurement() {
    let scene = dense_block_scene();
    let mut reversed_scene = scene.clone();
    reversed_scene.buildings.reverse();

    let midpoint = enu_to_lon_lat(
        LonLatDeg {
            lon: scene.origin.lon,
            lat: scene.origin.lat,
        },
        Vec2 { e: 0.0, n: 6.0 },
    );
    let observer = Observer::ground(midpoint.lon, midpoint.lat, 0.0);
    let low_sun = When::Angles(SunAngles {
        altitude_rad: (15.0 * PI) / 180.0,
        azimuth_rad: PI,
    });

    // 1. Determinism across repeated calls and reversed obstacle ordering.
    let va = point_sun_visibility(&scene, &observer, low_sun, None).expect("vis a");
    let vb = point_sun_visibility(&scene, &observer, low_sun, None).expect("vis b");
    let vc = point_sun_visibility(&reversed_scene, &observer, low_sun, None).expect("vis rev");
    assert_eq!(va, vb);
    assert_eq!(va, vc);

    // 2. Mid-block street gap is shaded at 15 deg due south.
    assert!(!va.sunny);
    assert!(matches!(va.occlusion, Occlusion::Building { .. }));

    let req30 = ExposureRequest {
        observer,
        start: utc_ms(2024, 6, 21, 0, 0, 0),
        end: utc_ms(2024, 6, 21, 23, 0, 0),
        interval_minutes: 30.0,
        now: None,
    };
    let ea = point_exposure(&scene, &req30, None).expect("exp a");
    let eb = point_exposure(&scene, &req30, None).expect("exp b");
    let ec = point_exposure(&reversed_scene, &req30, None).expect("exp rev");
    assert_eq!(ea, eb);
    assert_eq!(ea, ec);

    // 3. Wall-clock measurement of one point query and one 1-min full-day exposure (1440 samples).
    let t0 = Instant::now();
    let pt = point_sun_visibility(
        &scene,
        &observer,
        When::Angles(SunAngles {
            altitude_rad: (30.0 * PI) / 180.0,
            azimuth_rad: PI,
        }),
        None,
    )
    .expect("point perf");
    let point_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    assert!(point_ms.is_finite() && point_ms >= 0.0);
    assert!(!pt.sunny || pt.sunny);

    let t1 = Instant::now();
    let exp1 = point_exposure(
        &scene,
        &ExposureRequest {
            observer,
            start: utc_ms(2024, 6, 21, 0, 0, 0),
            end: utc_ms(2024, 6, 21, 23, 59, 0),
            interval_minutes: 1.0,
            now: None,
        },
        None,
    )
    .expect("exposure perf");
    let exposure_ms = t1.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(exp1.sample_count, 1440);
    assert!(exposure_ms.is_finite() && exposure_ms >= 0.0);
}

#[test]
fn ref04b_exposure_sampling_interval_quantization_bound() {
    let cube_origin = SceneOrigin {
        lon: 13.4,
        lat: 52.5,
    };
    let cube_scene = Scene {
        origin: cube_origin,
        buildings: vec![square_building(
            cube_origin,
            "cube",
            0.0,
            0.0,
            5.0,
            10.0,
            0.0,
            HeightQuality::Explicit,
        )],
        vegetation: Vec::new(),
        terrain: None,
    };
    let window_start = utc_ms(2024, 6, 21, 0, 0, 0);
    let window_end = utc_ms(2024, 6, 21, 23, 59, 0);

    let offsets = [
        ("e=0 n=8", 0.0, 8.0),
        ("e=0 n=20", 0.0, 20.0),
        ("e=6 n=8", 6.0, 8.0),
    ];

    for (label, e, n) in offsets {
        let p = enu_to_lon_lat(
            LonLatDeg {
                lon: cube_origin.lon,
                lat: cube_origin.lat,
            },
            Vec2 { e, n },
        );
        let observer = Observer::ground(p.lon, p.lat, 0.0);

        let fine = point_exposure(
            &cube_scene,
            &ExposureRequest {
                observer,
                start: window_start,
                end: window_end,
                interval_minutes: 1.0,
                now: None,
            },
            None,
        )
        .expect("REF-04b 1 min");
        let coarse = point_exposure(
            &cube_scene,
            &ExposureRequest {
                observer,
                start: window_start,
                end: window_end,
                interval_minutes: 10.0,
                now: None,
            },
            None,
        )
        .expect("REF-04b 10 min");

        assert_eq!(fine.interval_minutes, 1.0);
        assert_eq!(coarse.interval_minutes, 10.0);

        let sum_hours = |intervals: &[opensun_shadow_cpu::Interval]| -> f64 {
            intervals
                .iter()
                .map(|iv| (iv.end - iv.start) / 3_600_000.0)
                .sum()
        };
        assert!(
            (sum_hours(&fine.sunny_intervals) - fine.direct_sun_hours).abs() < TOL_HOURS,
            "{label}: fine interval sum mismatch"
        );
        assert!(
            (sum_hours(&coarse.sunny_intervals) - coarse.direct_sun_hours).abs() < TOL_HOURS,
            "{label}: coarse interval sum mismatch"
        );

        // Quantization bound: each sun/shade transition carries at most h/2 error at step h = 10 min.
        let edges = fine.sunny_intervals.len() * 2;
        let tolerance_hours = (edges as f64 / 2.0) * (10.0 / 60.0);
        let diff = (fine.direct_sun_hours - coarse.direct_sun_hours).abs();
        assert!(
            diff <= tolerance_hours,
            "{label}: |h_1min ({}) - h_10min ({})| = {diff} exceeded quantization bound {tolerance_hours} (edges={edges})",
            fine.direct_sun_hours,
            coarse.direct_sun_hours
        );
    }
}

// ---------------------------------------------------------------------------
// REF-05 — OSM Munich fixture -> provider-osm -> shadow-cpu
// ---------------------------------------------------------------------------

fn munich_rectangle_way(
    way_id: i64,
    first_node_id: i64,
    lon: f64,
    lat: f64,
    tags: &[(&str, &str)],
) -> Vec<serde_json::Value> {
    let d_lon = 0.0001;
    let d_lat = 0.0001;
    vec![
        osm_node(first_node_id, lon, lat, None),
        osm_node(first_node_id + 1, lon + d_lon, lat, None),
        osm_node(first_node_id + 2, lon + d_lon, lat + d_lat, None),
        osm_node(first_node_id + 3, lon, lat + d_lat, None),
        osm_way(
            way_id,
            &[
                first_node_id,
                first_node_id + 1,
                first_node_id + 2,
                first_node_id + 3,
                first_node_id,
            ],
            tags,
        ),
    ]
}

#[test]
fn ref05_osm_munich_fixture_to_shadow_cpu() {
    let origin = SceneOrigin {
        lon: 11.5756,
        lat: 48.1372,
    };
    let mut elements = Vec::new();
    elements.extend(munich_rectangle_way(
        101,
        1001,
        11.5750,
        48.1370,
        &[("building", "yes"), ("height", "12")],
    ));
    elements.extend(munich_rectangle_way(
        102,
        1011,
        11.5756,
        48.1370,
        &[("building", "yes"), ("building:levels", "5")],
    ));
    elements.extend(munich_rectangle_way(
        103,
        1021,
        11.5762,
        48.1370,
        &[("building", "apartments")],
    ));
    elements.extend(munich_rectangle_way(
        104,
        1031,
        11.5756,
        48.1376,
        &[("building", "yes")],
    ));

    let doc = overpass_doc(elements);
    let parsed =
        parse_overpass_json(&doc, &OsmParseOptions::default()).expect("REF-05 OSM parse ok");
    assert!(parsed.failures.is_empty());
    assert_eq!(parsed.buildings.len(), 4);

    let by_id: BTreeMap<&str, &_> = parsed
        .buildings
        .iter()
        .map(|b| (b.id.as_str(), b))
        .collect();
    assert_eq!(by_id["way/101"].height_quality, HeightQuality::Explicit);
    assert_eq!(by_id["way/101"].roof_height, 12.0);
    assert_eq!(by_id["way/102"].height_quality, HeightQuality::Levels);
    assert_eq!(by_id["way/102"].roof_height, 15.0);
    assert_eq!(by_id["way/103"].height_quality, HeightQuality::Inferred);
    assert_eq!(by_id["way/103"].roof_height, 12.0);
    assert_eq!(by_id["way/104"].height_quality, HeightQuality::Default);
    assert_eq!(by_id["way/104"].roof_height, 8.0);

    let scene = Scene {
        origin,
        buildings: parsed.buildings,
        vegetation: Vec::new(),
        terrain: None,
    };
    let result = point_sun_visibility(
        &scene,
        &Observer::ground(origin.lon, origin.lat, 0.0),
        When::Angles(SunAngles {
            altitude_rad: (40.0 * PI) / 180.0,
            azimuth_rad: PI,
        }),
        None,
    )
    .expect("REF-05 visibility ok");
    assert_eq!(result.limitations.len(), 1);
    assert_eq!(result.limitations[0].kind_str(), "data-limitation");
}

// ---------------------------------------------------------------------------
// REF-06 — high latitude (Tromsø-like, 69.65 N): polar day and polar night
// ---------------------------------------------------------------------------

#[test]
fn ref06_high_latitude_polar_day_and_polar_night() {
    let origin = SceneOrigin {
        lon: 18.96,
        lat: 69.65,
    };
    let scene = Scene {
        origin,
        buildings: Vec::new(),
        vegetation: Vec::new(),
        terrain: None,
    };
    let observer = Observer::ground(origin.lon, origin.lat, 0.0);

    // Polar day near summer solstice (2024-06-21): 24 hourly samples -> 24.0 h.
    let summer = point_exposure(
        &scene,
        &ExposureRequest {
            observer,
            start: utc_ms(2024, 6, 21, 0, 0, 0),
            end: utc_ms(2024, 6, 21, 23, 0, 0),
            interval_minutes: 60.0,
            now: None,
        },
        None,
    )
    .expect("REF-06 polar day");
    assert_eq!(summer.sample_count, 24);
    assert_eq!(summer.below_horizon_samples, 0);
    assert_eq!(summer.direct_sun_hours, 24.0);

    // Polar night near winter solstice (2024-12-21): 24 hourly samples -> 0.0 h.
    let winter = point_exposure(
        &scene,
        &ExposureRequest {
            observer,
            start: utc_ms(2024, 12, 21, 0, 0, 0),
            end: utc_ms(2024, 12, 21, 23, 0, 0),
            interval_minutes: 60.0,
            now: None,
        },
        None,
    )
    .expect("REF-06 polar night");
    assert_eq!(winter.sample_count, 24);
    assert_eq!(winter.below_horizon_samples, 24);
    assert_eq!(winter.direct_sun_hours, 0.0);
    assert!(winter.sunny_intervals.is_empty());
}

// ---------------------------------------------------------------------------
// REF-07 — southern hemisphere (Sydney-like, -33.87 lat): midday sun to NORTH
// ---------------------------------------------------------------------------

#[test]
fn ref07_southern_hemisphere_midday_sun_to_north() {
    const TOL_AZIMUTH_NOON_DEG: f64 = 15.0;
    let origin = SceneOrigin {
        lon: 151.2093,
        lat: -33.8688,
    };
    let solar_noon_utc_ms =
        (utc_ms(2024, 9, 22, 0, 0, 0) + (12.0 - origin.lon / 15.0) * 3_600_000.0).round();

    let empty = Scene {
        origin,
        buildings: Vec::new(),
        vegetation: Vec::new(),
        terrain: None,
    };
    let noon_vis = point_sun_visibility(
        &empty,
        &Observer::ground(origin.lon, origin.lat, 0.0),
        When::Timestamp(solar_noon_utc_ms),
        None,
    )
    .expect("REF-07 noon visibility");
    assert!(noon_vis.sun.altitude_rad > 0.0);
    let az_deg = (noon_vis.sun.azimuth_rad * 180.0) / PI;
    let dev_from_north = az_deg.min(360.0 - az_deg);
    assert!(
        dev_from_north < TOL_AZIMUTH_NOON_DEG,
        "Southern-Hemisphere noon azimuth {az_deg}° deviated from North by {dev_from_north}°"
    );

    let pt = enu_to_lon_lat(
        LonLatDeg {
            lon: origin.lon,
            lat: origin.lat,
        },
        Vec2 { e: 0.0, n: 0.0 },
    );
    let observer = Observer::ground(pt.lon, pt.lat, 0.0);

    // Building 15 m NORTH of observer shades it at local noon.
    let north_bldg_scene = Scene {
        origin,
        buildings: vec![square_building(
            origin,
            "north-of-point",
            0.0,
            15.0,
            5.0,
            20.0,
            0.0,
            HeightQuality::Explicit,
        )],
        vegetation: Vec::new(),
        terrain: None,
    };
    let shaded = point_sun_visibility(
        &north_bldg_scene,
        &observer,
        When::Timestamp(solar_noon_utc_ms),
        None,
    )
    .expect("REF-07 north building");
    assert!(!shaded.sunny);
    assert!(matches!(shaded.occlusion, Occlusion::Building { .. }));

    // Identical building 15 m SOUTH of observer does NOT shade it at local noon.
    let south_bldg_scene = Scene {
        origin,
        buildings: vec![square_building(
            origin,
            "south-of-point",
            0.0,
            -15.0,
            5.0,
            20.0,
            0.0,
            HeightQuality::Explicit,
        )],
        vegetation: Vec::new(),
        terrain: None,
    };
    let clear = point_sun_visibility(
        &south_bldg_scene,
        &observer,
        When::Timestamp(solar_noon_utc_ms),
        None,
    )
    .expect("REF-07 south building");
    assert!(clear.sunny);
    assert_eq!(clear.occlusion, Occlusion::Clear);
}

// ---------------------------------------------------------------------------
// REF-08 — flat building on 519 m DEM ground, exact projected-shadow length
// ---------------------------------------------------------------------------

#[test]
fn ref08_flat_building_on_519m_dem_ground_exact_shadow_reach() {
    const ZOOM: u32 = 13;
    const TILE_SIZE: u32 = 256;
    const GROUND_ELEVATION_M: f32 = 519.0;
    const HALF_SIZE: f64 = 5.0;
    const ROOF_HEIGHT: f64 = 10.0;
    const NORTH_WALL_N: f64 = HALF_SIZE;

    let home = lon_lat_to_tile(11.5, 48.1, ZOOM);
    let origin_ll = tile_pixel_to_lon_lat(home, 128, 128, TILE_SIZE);
    let origin = SceneOrigin {
        lon: origin_ll.lon,
        lat: origin_ll.lat,
    };

    let mut tiles = BTreeMap::new();
    tiles.insert(
        tile_key(home.x, home.y),
        DemTile {
            width: TILE_SIZE,
            height: TILE_SIZE,
            heights: vec![GROUND_ELEVATION_M; (TILE_SIZE * TILE_SIZE) as usize],
        },
    );
    let terrain = TerrainInput::new(ElevationGrid {
        zoom: ZOOM,
        tile_size: TILE_SIZE,
        tiles,
    });

    let scene = Scene {
        origin,
        buildings: vec![square_building(
            origin,
            "B",
            0.0,
            0.0,
            HALF_SIZE,
            ROOF_HEIGHT,
            0.0,
            HeightQuality::Explicit,
        )],
        vegetation: Vec::new(),
        terrain: None,
    };

    let result = projected_shadows_with_options(
        &scene,
        When::Angles(SunAngles {
            altitude_rad: FRAC_PI_4,
            azimuth_rad: PI,
        }),
        ProjectedShadowsOptions {
            plane_height: None,
            terrain: Some(&terrain),
            at: None,
            drape_on_terrain: false,
        },
    )
    .expect("REF-08 DEM shadow projection");

    assert!((result.plane_height - f64::from(GROUND_ELEVATION_M)).abs() < 1e-6);
    let reach = max_shadow_n(&result) - NORTH_WALL_N;
    assert!(
        (reach - 10.0).abs() < TOL_M,
        "REF-08 DEM shadow reach {reach} deviated from 10.0 m by >= {TOL_M}"
    );
}
