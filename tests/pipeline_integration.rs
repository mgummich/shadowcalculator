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
            bbox: bbox_around(origin.lat, origin.lon, 30.0),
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
