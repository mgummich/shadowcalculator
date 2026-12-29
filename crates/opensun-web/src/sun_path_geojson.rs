//! GeoJSON projection of topocentric [`SunPathDiagram`] arcs onto a local metric compass dome.

use crate::params::format_offset_hhmm;
use opensun_data_model::SceneOrigin;
use opensun_geometry::{LonLatDeg, Vec2, enu_to_lon_lat};
use opensun_solar::{SunPathDayArc, SunPathDiagram, SunPathSample};
use serde_json::{Value, json};
use std::f64::consts::PI;

const COMPASS_RING_SEGMENTS: usize = 64;

fn project_dome_point(origin_ll: LonLatDeg, sample: SunPathSample, radius_m: f64) -> [f64; 2] {
    let r = radius_m * sample.altitude_rad.max(0.0).cos();
    let e = r * sample.azimuth_rad.sin();
    let n = r * sample.azimuth_rad.cos();
    let ll = enu_to_lon_lat(origin_ll, Vec2 { e, n });
    [ll.lon, ll.lat]
}

fn push_arc_feature(
    features: &mut Vec<Value>,
    origin_ll: LonLatDeg,
    arc: &SunPathDayArc,
    radius_m: f64,
    kind: &str,
) {
    if arc.samples.len() < 2 {
        return;
    }
    let coords: Vec<[f64; 2]> = arc
        .samples
        .iter()
        .map(|&s| project_dome_point(origin_ll, s, radius_m))
        .collect();
    features.push(json!({
        "type": "Feature",
        "geometry": { "type": "LineString", "coordinates": coords },
        "properties": { "kind": kind }
    }));
}

/// Project active-day and solstice solar trajectories onto a horizontal compass dome of `radius_metres`.
pub fn sun_path_to_geojson(
    anchor: SceneOrigin,
    diagram: &SunPathDiagram,
    radius_metres: f64,
) -> Value {
    let origin_ll = LonLatDeg {
        lon: anchor.lon,
        lat: anchor.lat,
    };
    let mut features = Vec::new();

    // 1. Outer geometric-horizon compass ring
    let mut ring = Vec::with_capacity(COMPASS_RING_SEGMENTS + 1);
    for i in 0..=COMPASS_RING_SEGMENTS {
        let az = (2.0 * PI * (i as f64)) / (COMPASS_RING_SEGMENTS as f64);
        let ll = enu_to_lon_lat(
            origin_ll,
            Vec2 {
                e: radius_metres * az.sin(),
                n: radius_metres * az.cos(),
            },
        );
        ring.push([ll.lon, ll.lat]);
    }
    features.push(json!({
        "type": "Feature",
        "geometry": { "type": "LineString", "coordinates": ring },
        "properties": { "kind": "horizon" }
    }));

    // 2. Cardinal N / E / S / W markers
    for (label, e, n) in [
        ("N", 0.0, radius_metres * 1.07),
        ("E", radius_metres * 1.07, 0.0),
        ("S", 0.0, -radius_metres * 1.07),
        ("W", -radius_metres * 1.07, 0.0),
    ] {
        let ll = enu_to_lon_lat(origin_ll, Vec2 { e, n });
        features.push(json!({
            "type": "Feature",
            "geometry": { "type": "Point", "coordinates": [ll.lon, ll.lat] },
            "properties": { "kind": "cardinal", "label": label }
        }));
    }

    // 3. Summer solstice, winter solstice, and active-day arcs
    push_arc_feature(
        &mut features,
        origin_ll,
        &diagram.summer_solstice,
        radius_metres,
        "summer",
    );
    push_arc_feature(
        &mut features,
        origin_ll,
        &diagram.winter_solstice,
        radius_metres,
        "winter",
    );
    push_arc_feature(
        &mut features,
        origin_ll,
        &diagram.active_day,
        radius_metres,
        "active",
    );

    // 4. Current sun ray and marker when above horizon
    if diagram.current.altitude_rad > 0.0 {
        let sun_pt = project_dome_point(origin_ll, diagram.current, radius_metres);
        features.push(json!({
            "type": "Feature",
            "geometry": {
                "type": "LineString",
                "coordinates": [[anchor.lon, anchor.lat], sun_pt]
            },
            "properties": { "kind": "ray" }
        }));
        features.push(json!({
            "type": "Feature",
            "geometry": { "type": "Point", "coordinates": sun_pt },
            "properties": { "kind": "sun", "label": "\u{2600}" }
        }));
    }

    json!({
        "type": "FeatureCollection",
        "features": features
    })
}

/// Format concise sunrise / solar-noon / sunset readout using the active timezone display offset.
pub fn format_sun_path_summary(diagram: &SunPathDiagram, offset_minutes: i32) -> String {
    let sr = diagram
        .active_day
        .sunrise_ms
        .map(|t| format_offset_hhmm(t, offset_minutes))
        .unwrap_or_else(|| "none".to_string());
    let noon = format_offset_hhmm(diagram.active_day.solar_noon_ms, offset_minutes);
    let peak = diagram.active_day.peak_altitude_rad.to_degrees();
    let ss = diagram
        .active_day
        .sunset_ms
        .map(|t| format_offset_hhmm(t, offset_minutes))
        .unwrap_or_else(|| "none".to_string());
    format!("Sunrise {sr} \u{00b7} Noon {noon} ({peak:.1}\u{00b0}) \u{00b7} Sunset {ss}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensun_solar::compute_sun_path_diagram;

    #[test]
    fn sun_path_geojson_emits_compass_solstices_and_sun_marker() {
        let origin = SceneOrigin {
            lon: 11.5756,
            lat: 48.1372,
        };
        let diag =
            compute_sun_path_diagram(origin.lat, origin.lon, 1_782_043_200_000.0, 15.0).unwrap();
        let fc = sun_path_to_geojson(origin, &diag, 45.0);
        let feats = fc["features"].as_array().unwrap();
        assert!(feats.iter().any(|f| f["properties"]["kind"] == "horizon"));
        assert!(feats.iter().any(|f| f["properties"]["kind"] == "active"));
        assert!(feats.iter().any(|f| f["properties"]["kind"] == "summer"));
        assert!(feats.iter().any(|f| f["properties"]["kind"] == "winter"));
        assert!(feats.iter().any(|f| f["properties"]["kind"] == "sun"));

        let summary = format_sun_path_summary(&diag, 120);
        assert!(summary.contains("Sunrise") && summary.contains("Sunset"));
    }
}
