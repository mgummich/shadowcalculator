//! Black-box integration tests exercising the public `opensun` library façade end-to-end.

use opensun::analysis::{
    ComputeBackend, EmulatorGpuExecutor, SpatialGridAnalysisRequest, ZeroClock,
    analyze_spatial_grid, bbox_around, import_provider_json,
};
use opensun::data_model::{HeightMethod, HeightQuality, SceneOrigin};
use opensun::geometry::{LonLatDeg, Vec2, enu_to_lon_lat};
use opensun::providers::cityjson::{CrsSpec, lon_lat_to_utm};
use opensun::shadow_cpu::{Observer, Occlusion, SunAngles, When, point_sun_visibility};
use serde_json::json;
use std::f64::consts::{FRAC_PI_4, PI};
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

fn poll_ready<F: Future>(fut: F) -> F::Output {
    let mut cx = Context::from_waker(Waker::noop());
    match pin!(fut).poll(&mut cx) {
        Poll::Ready(val) => val,
        Poll::Pending => panic!("synchronous test executor unexpectedly returned Poll::Pending"),
    }
}

#[test]
fn facade_conflates_epsg25832_lod2_cityjson_with_overture_and_evaluates_3d_ridge_and_gpu_grid() {
    let origin = SceneOrigin {
        lon: 11.5756,
        lat: 48.1372,
    };
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    let crs = CrsSpec::Etrs89Utm {
        epsg: 25832,
        zone: 32,
    };
    let utm_at = |de: f64, dn: f64, z: f64| -> [f64; 3] {
        let ll = enu_to_lon_lat(origin_ll, Vec2 { e: de, n: dn });
        let (ue, un) = lon_lat_to_utm(ll.lon, ll.lat, crs).expect("valid UTM 32N");
        [ue, un, z]
    };

    let cityjson_doc = json!({
        "type": "CityJSON",
        "version": "1.1",
        "metadata": {
            "referenceSystem": "https://www.opengis.net/def/crs/EPSG/0/25832"
        },
        "vertices": [
            utm_at(-5.0, -5.0, 520.0),
            utm_at(5.0, -5.0, 520.0),
            utm_at(5.0, 5.0, 520.0),
            utm_at(-5.0, 5.0, 520.0),
            utm_at(-5.0, -5.0, 523.0),
            utm_at(5.0, -5.0, 523.0),
            utm_at(5.0, 5.0, 523.0),
            utm_at(-5.0, 5.0, 523.0),
            utm_at(5.0, 0.0, 529.0),
            utm_at(-5.0, 0.0, 529.0)
        ],
        "CityObjects": {
            "bldg-1": {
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
                        [[4, 5, 8, 9]],
                        [[6, 7, 9, 8]]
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
        }
    });

    let sw = enu_to_lon_lat(origin_ll, Vec2 { e: -5.0, n: -5.0 });
    let se = enu_to_lon_lat(origin_ll, Vec2 { e: 5.0, n: -5.0 });
    let ne = enu_to_lon_lat(origin_ll, Vec2 { e: 5.0, n: 5.0 });
    let nw = enu_to_lon_lat(origin_ll, Vec2 { e: -5.0, n: 5.0 });
    let overture_doc = json!({
        "type": "FeatureCollection",
        "features": [{
            "type": "Feature",
            "id": "gers-munich-1",
            "properties": {
                "num_floors": 2,
                "sources": [{ "dataset": "OpenStreetMap", "record_id": "w1" }]
            },
            "geometry": {
                "type": "Polygon",
                "coordinates": [[
                    [sw.lon, sw.lat],
                    [se.lon, se.lat],
                    [ne.lon, ne.lat],
                    [nw.lon, nw.lat],
                    [sw.lon, sw.lat]
                ]]
            }
        }]
    });

    let after_cityjson =
        import_provider_json(&cityjson_doc.to_string(), origin, None, &ZeroClock).unwrap();
    let merged = import_provider_json(
        &overture_doc.to_string(),
        origin,
        Some(&after_cityjson),
        &ZeroClock,
    )
    .unwrap();

    // Conflation merges overlapping footprints into 1 building, preserving surveyed 3 m eaves + 9 m LoD2 ridge.
    assert_eq!(merged.scene.buildings.len(), 1);
    let building = &merged.scene.buildings[0];
    assert_eq!(building.height_quality, HeightQuality::Surveyed);
    assert!((building.roof_height - 3.0).abs() < 1e-6);
    assert_eq!(building.height_method, Some(HeightMethod::AuthoritativeLod));
    let roof = building.roof.as_ref().expect("surveyed LoD2 roof record");
    assert!((roof.ridge_height.unwrap() - 9.0).abs() < 1e-6);
    assert_eq!(roof.faces_3d.len(), 2);
    assert_eq!(merged.conflict_count, 1);

    // At 45° southern sun, the 9 m ridge at n = 0 shades an observer at n = +8.5 m (which 3 m eaves would miss).
    let north_obs_ll = enu_to_lon_lat(origin_ll, Vec2 { e: 0.0, n: 8.5 });
    let vis = point_sun_visibility(
        &merged.scene,
        &Observer::ground(north_obs_ll.lon, north_obs_ll.lat, 0.0),
        When::Angles(SunAngles {
            altitude_rad: FRAC_PI_4,
            azimuth_rad: PI,
        }),
        None,
    )
    .unwrap();
    assert!(!vis.sunny);
    assert!(matches!(vis.occlusion, Occlusion::Building { .. }));

    // Parity-gated 2D spatial grid via EmulatorGpuExecutor passes CPU-vs-WGSL validation.
    let grid_res = poll_ready(analyze_spatial_grid(
        &SpatialGridAnalysisRequest {
            loaded: &merged,
            bbox: bbox_around(origin.lon, origin.lat, 30.0),
            cols: Some(6),
            rows: Some(6),
            observer_height_metres: Some(1.6),
            timestamp: 1_782_043_200_000.0,
            interval_minutes: Some(30.0),
            surface: None,
            linke_turbidity: None,
        },
        Some(&EmulatorGpuExecutor),
        &ZeroClock,
    ))
    .unwrap();

    assert_eq!(grid_res.backend, ComputeBackend::WebGpu);
    assert!(grid_res.gpu_parity.as_ref().is_some_and(|p| p.passed));
    assert_eq!(grid_res.grid.cells.len(), 36);
}

#[test]
fn bvh_serde_slider_fast_path_and_polar_antimeridian_bounds_preserve_exact_semantics() {
    use opensun::analysis::{
        PointAnalysisRequest, PreparedScene, ProjectedShadowsOptions, analyze_point,
        analyze_point_with_prepared, prepare_scene, projected_shadows_from_prepared,
        projected_shadows_with_options,
    };
    use opensun::data_model::{BuildingObstacle, Footprint, Scene, Source};
    use opensun::shadow_cpu::{
        SpatialGridBBox, SpatialGridRequest, spatial_exposure_grid, visibility_at,
    };

    let origin = SceneOrigin {
        lon: 11.5756,
        lat: 48.1372,
    };
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    let rect_fp = |e0: f64, e1: f64, n0: f64, n1: f64| -> Footprint {
        let c0 = enu_to_lon_lat(origin_ll, Vec2 { e: e0, n: n0 });
        let c1 = enu_to_lon_lat(origin_ll, Vec2 { e: e1, n: n0 });
        let c2 = enu_to_lon_lat(origin_ll, Vec2 { e: e1, n: n1 });
        let c3 = enu_to_lon_lat(origin_ll, Vec2 { e: e0, n: n1 });
        Footprint::Polygon(vec![vec![
            vec![c0.lon, c0.lat],
            vec![c1.lon, c1.lat],
            vec![c2.lon, c2.lat],
            vec![c3.lon, c3.lat],
            vec![c0.lon, c0.lat],
        ]])
    };

    // Two colinear buildings due south of observer `(0, 0)`: `"bldg-alpha"` (farther, sorted first)
    // and `"bldg-zeta"` (closer, sorted second) both block a 30° southern sun ray.
    // Linear-order semantics require reporting `"bldg-alpha"`, including after JSON round-trip.
    let scene = Scene {
        origin,
        buildings: vec![
            BuildingObstacle {
                id: "bldg-zeta".to_string(),
                footprint: rect_fp(-4.0, 4.0, -10.0, -6.0),
                base_height: 0.0,
                roof_height: 15.0,
                height_quality: HeightQuality::Explicit,
                source: Source {
                    provider: "osm".to_string(),
                    source_id: "way/2".to_string(),
                },
                quality: None,
                height_method: None,
                roof: None,
                conflicts: None,
                merged_from: None,
            },
            BuildingObstacle {
                id: "bldg-alpha".to_string(),
                footprint: rect_fp(-4.0, 4.0, -18.0, -14.0),
                base_height: 0.0,
                roof_height: 20.0,
                height_quality: HeightQuality::Explicit,
                source: Source {
                    provider: "osm".to_string(),
                    source_id: "way/1".to_string(),
                },
                quality: None,
                height_method: None,
                roof: None,
                conflicts: None,
                merged_from: None,
            },
        ],
        vegetation: vec![],
        terrain: None,
    };

    let obs = Observer::ground(origin.lon, origin.lat, 1.6);
    let low_south = When::Angles(SunAngles {
        altitude_rad: 30.0_f64.to_radians(),
        azimuth_rad: PI,
    });
    let direct_vis = point_sun_visibility(&scene, &obs, low_south, None).unwrap();
    assert_eq!(
        direct_vis.occlusion,
        Occlusion::Building {
            obstacle_id: "bldg-alpha".to_string()
        }
    );

    let prepared = prepare_scene(&scene, None).unwrap();
    let round_tripped: PreparedScene =
        serde_json::from_str(&serde_json::to_string(&prepared).unwrap()).unwrap();
    assert_eq!(round_tripped.buildings.len(), prepared.buildings.len());
    assert_eq!(round_tripped, round_tripped.clone());
    let deser_vis = visibility_at(
        &round_tripped,
        opensun::geometry::Vec3 {
            e: 0.0,
            n: 0.0,
            u: 1.6,
        },
        0.0,
        &obs,
        low_south,
        None,
    )
    .unwrap();
    assert_eq!(deser_vis, direct_vis);

    // Stateless PreparedScene reuse (`analyze_point_with_prepared` + `projected_shadows_from_prepared`)
    // must match cold `analyze_point` + `projected_shadows_with_options` across the solar day,
    // including custom `linke_turbidity` and without leaking instant-only limitations across timestamps.
    let mut loaded = import_provider_json(
        r#"{"type":"FeatureCollection","features":[]}"#,
        origin,
        None,
        &ZeroClock,
    )
    .unwrap();
    loaded.scene = scene;
    loaded.building_count = 2;

    let base_ts = 1_782_043_200_000.0; // 2026-06-21T12:00:00Z
    for linke_turbidity in [None, Some(4.5)] {
        for offset_hours in [-6.0, -3.0, -1.0, 0.0, 2.5, 5.5, 9.0] {
            let ts = base_ts + offset_hours * 3_600_000.0;
            let req = PointAnalysisRequest {
                loaded: &loaded,
                lon: origin.lon,
                lat: origin.lat,
                observer_height_metres: Some(1.6),
                timestamp: ts,
                interval_minutes: Some(15.0),
                surface: None,
                linke_turbidity,
            };
            let fast_pt = analyze_point_with_prepared(&req, Some(&prepared), &ZeroClock).unwrap();
            let cold_pt = analyze_point(&req, &ZeroClock).unwrap();
            assert_eq!(fast_pt.visibility, cold_pt.visibility);
            assert_eq!(fast_pt.exposure, cold_pt.exposure);

            let fast_sh = projected_shadows_from_prepared(
                loaded.scene.origin,
                &prepared,
                When::Timestamp(ts),
                ProjectedShadowsOptions::default(),
            )
            .unwrap();
            let cold_sh = projected_shadows_with_options(
                &loaded.scene,
                When::Timestamp(ts),
                ProjectedShadowsOptions::default(),
            )
            .unwrap();
            assert_eq!(fast_sh, cold_sh);
        }
    }

    let clear_tl = analyze_point_with_prepared(
        &PointAnalysisRequest {
            loaded: &loaded,
            lon: origin.lon,
            lat: origin.lat,
            observer_height_metres: Some(1.6),
            timestamp: base_ts - 3.0 * 3_600_000.0,
            interval_minutes: Some(15.0),
            surface: None,
            linke_turbidity: Some(2.0),
        },
        Some(&prepared),
        &ZeroClock,
    )
    .unwrap();
    let hazy_tl = analyze_point_with_prepared(
        &PointAnalysisRequest {
            loaded: &loaded,
            lon: origin.lon,
            lat: origin.lat,
            observer_height_metres: Some(1.6),
            timestamp: base_ts - 3.0 * 3_600_000.0,
            interval_minutes: Some(15.0),
            surface: None,
            linke_turbidity: Some(5.0),
        },
        Some(&prepared),
        &ZeroClock,
    )
    .unwrap();
    assert!(
        clear_tl.visibility.dni_wm2 > hazy_tl.visibility.dni_wm2
            && clear_tl.exposure.global_irradiation_wh_per_m2
                > hazy_tl.exposure.global_irradiation_wh_per_m2,
        "custom linke_turbidity must affect both instantaneous DNI and daily GTI with PreparedScene"
    );

    // Polar and antimeridian `bbox_around` coordinates stay within valid WGS84 grid bounds.
    for (lon, lat) in [(0.0, 90.0), (179.999, 48.1372), (-179.999, -33.8688)] {
        let b = bbox_around(lon, lat, 200.0);
        let empty_scene = Scene {
            origin: SceneOrigin { lon, lat },
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let grid = spatial_exposure_grid(
            &empty_scene,
            &SpatialGridRequest {
                bbox: SpatialGridBBox {
                    south: b.south,
                    west: b.west,
                    north: b.north,
                    east: b.east,
                },
                cols: 2,
                rows: 2,
                height_above_ground: 1.6,
                start: base_ts,
                end: base_ts + 3_600_000.0,
                interval_minutes: 30.0,
                surface: None,
                linke_turbidity: None,
            },
            None,
        )
        .unwrap();
        assert_eq!(grid.cells.len(), 4);
    }
}
