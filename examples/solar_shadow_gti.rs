//! End-to-end runnable OpenSun example:
//! 1. Reprojects and imports an `EPSG:25832` (ETRS89 / UTM 32N) LoD2 gabled building in Munich.
//! 2. Evaluates NREL SPA topocentric sun position on the June solstice (`2026-06-21T12:00:00Z`).
//! 3. Computes 3D shadow visibility, hemispherical Sky View Factor (`SVF`), Hay-Davies `GTI`,
//!    daily plane-of-array irradiation (`Wh/m²`), and NREL PVWatts v5 specific yield (`kWh/kWp`).

use opensun::analysis::{PointAnalysisRequest, ZeroClock, analyze_point, import_provider_json};
use opensun::data_model::{OpenSunResult, SceneOrigin};
use opensun::geometry::{LonLatDeg, Vec2, enu_to_lon_lat};
use opensun::providers::cityjson::{CrsSpec, lon_lat_to_utm};
use opensun::shadow_cpu::{Observer, sky_view_factor};
use opensun::solar::{SunPositionInput, SurfaceOrientation, get_sun_position};
use std::f64::consts::PI;

fn run_demo() -> OpenSunResult<(bool, f64, f64, f64)> {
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
    let utm_vertex = |de: f64, dn: f64, z: f64| -> String {
        let ll = enu_to_lon_lat(origin_ll, Vec2 { e: de, n: dn });
        let (e, n) = lon_lat_to_utm(ll.lon, ll.lat, crs).expect("valid Munich UTM 32N coordinate");
        format!("[{e:.4}, {n:.4}, {z:.2}]")
    };

    let vertices_json = [
        utm_vertex(-5.0, -5.0, 520.0),
        utm_vertex(5.0, -5.0, 520.0),
        utm_vertex(5.0, 5.0, 520.0),
        utm_vertex(-5.0, 5.0, 520.0),
        utm_vertex(-5.0, -5.0, 523.0),
        utm_vertex(5.0, -5.0, 523.0),
        utm_vertex(5.0, 5.0, 523.0),
        utm_vertex(-5.0, 5.0, 523.0),
        utm_vertex(5.0, 0.0, 529.0),
        utm_vertex(-5.0, 0.0, 529.0),
    ]
    .join(",");

    let cityjson = format!(
        r#"{{
          "type": "CityJSON",
          "version": "1.1",
          "metadata": {{ "referenceSystem": "https://www.opengis.net/def/crs/EPSG/0/25832" }},
          "vertices": [{vertices_json}],
          "CityObjects": {{
            "munich-gable-1": {{
              "type": "Building",
              "attributes": {{ "roofType": "gabled" }},
              "geometry": [{{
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
                "semantics": {{
                  "surfaces": [
                    {{ "type": "GroundSurface" }},
                    {{ "type": "WallSurface" }},
                    {{ "type": "RoofSurface" }}
                  ],
                  "values": [[0, 1, 1, 1, 1, 2, 2]]
                }}
              }}]
            }}
          }}
        }}"#
    );

    let loaded = import_provider_json(&cityjson, origin, None, &ZeroClock)?;

    // 2026-06-21T12:00:00Z (UTC epoch milliseconds)
    let timestamp_ms = 1_782_043_200_000.0;
    let observer_ll = enu_to_lon_lat(origin_ll, Vec2 { e: 0.0, n: -12.0 });
    let south_roof_35 = SurfaceOrientation {
        tilt_rad: 35.0 * PI / 180.0,
        azimuth_rad: PI,
    };

    let sun = get_sun_position(SunPositionInput {
        latitude: observer_ll.lat,
        longitude: observer_ll.lon,
        timestamp: timestamp_ms,
    });
    let point = analyze_point(
        &PointAnalysisRequest {
            loaded: &loaded,
            lon: observer_ll.lon,
            lat: observer_ll.lat,
            observer_height_metres: Some(1.6),
            timestamp: timestamp_ms,
            interval_minutes: Some(15.0),
            surface: Some(south_roof_35),
            linke_turbidity: None,
        },
        &ZeroClock,
    )?;
    let svf = sky_view_factor(
        &loaded.scene,
        &Observer {
            lon: observer_ll.lon,
            lat: observer_ll.lat,
            height_above_ground: 1.6,
            surface: Some(south_roof_35),
            linke_turbidity: None,
        },
        Some(timestamp_ms),
        None,
        None,
    )?;

    println!(
        "Sun elevation: {:.2}° | Azimuth: {:.2}°",
        sun.altitude.to_degrees(),
        sun.azimuth.to_degrees()
    );
    println!(
        "Sunny: {} | GTI: {:.1} W/m² | SVF (35° South): {:.3}",
        point.visibility.sunny, point.visibility.gti_wm2, svf.svf_surface
    );
    println!(
        "Daily Sun Hours: {:.2} h | Daily GTI: {:.0} Wh/m² | Specific PV Yield: {:.2} kWh/kWp",
        point.exposure.direct_sun_hours,
        point.exposure.global_irradiation_wh_per_m2,
        point.exposure.specific_pv_yield_kwh_per_kwp
    );

    Ok((
        point.visibility.sunny,
        point.visibility.gti_wm2,
        svf.svf_surface,
        point.exposure.specific_pv_yield_kwh_per_kwp,
    ))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run_demo()?;
    Ok(())
}

#[test]
fn solar_shadow_gti_example_produces_physical_values() {
    let (sunny, gti_wm2, svf_surface, pv_yield) = run_demo().expect("example must succeed");
    assert!(sunny);
    assert!(gti_wm2 > 700.0);
    assert!(svf_surface > 0.5 && svf_surface <= 1.0);
    assert!(pv_yield > 4.0);
}
