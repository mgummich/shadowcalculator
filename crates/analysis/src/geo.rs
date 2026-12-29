//! Pure geo helpers: solar-day window (`lon/15` hours from UTC) and bbox sizing.

use opensun_terrain::EARTH_RADIUS_M;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const HOUR_MS: f64 = 3_600_000.0;
const DAY_MS: f64 = 24.0 * HOUR_MS;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SolarDay {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnalysisBBox {
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
}

/// 24 h window centred on the observer's mean solar noon (`offset = lon / 15` hours from UTC).
pub fn solar_day_window(lon: f64, timestamp_ms: f64) -> SolarDay {
    let offset_ms = (lon / 15.0) * HOUR_MS;
    let local_solar_time = timestamp_ms + offset_ms;
    let local_day_start = (local_solar_time / DAY_MS).floor() * DAY_MS;
    let noon_utc = local_day_start + DAY_MS / 2.0 - offset_ms;
    SolarDay {
        start: noon_utc - DAY_MS / 2.0,
        end: noon_utc + DAY_MS / 2.0,
    }
}

/// WGS84 bounding box of `radius_metres` around `(lon, lat)`, clamping latitude to `[-90, 90]`
/// and longitude to `[-180, 180]` while guarding `cos(lat)` near the geographic poles.
pub fn bbox_around(lon: f64, lat: f64, radius_metres: f64) -> AnalysisBBox {
    let lat_span_deg = (radius_metres / EARTH_RADIUS_M) * (180.0 / PI);
    let cos_lat = (lat * PI / 180.0).cos().abs().max(1e-4);
    let lon_span_deg = (lat_span_deg / cos_lat).min(180.0);
    let mut west = (lon - lon_span_deg).clamp(-180.0, 180.0);
    let mut east = (lon + lon_span_deg).clamp(-180.0, 180.0);
    if radius_metres > 0.0 && west >= east {
        if east >= 180.0 {
            west = (180.0 - 2.0 * lon_span_deg).max(-180.0);
        } else {
            east = (-180.0 + 2.0 * lon_span_deg).min(180.0);
        }
    }
    AnalysisBBox {
        south: (lat - lat_span_deg).max(-90.0),
        west,
        north: (lat + lat_span_deg).min(90.0),
        east,
    }
}

/// Midpoint sample window `[sample_start, sample_end]` for a 24 h [`SolarDay`] discretized at `step_ms`.
pub(crate) fn solar_day_sample_bounds(day: SolarDay, step_ms: f64) -> (f64, f64) {
    if step_ms <= day.end - day.start {
        let half_ms = 0.5 * step_ms;
        let eps_ms = (half_ms * 1e-6).min(1.0);
        (day.start + half_ms, (day.end - half_ms) + eps_ms)
    } else {
        (day.start, day.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solar_day_window_is_24h_and_shifts_with_longitude() {
        let gmt = solar_day_window(0.0, 1_718_964_000_000.0); // 2024-06-21T10:00Z
        assert_eq!(gmt.end - gmt.start, DAY_MS);
        let east15 = solar_day_window(15.0, 1_718_964_000_000.0);
        assert!((gmt.start - east15.start - HOUR_MS).abs() < 1e-6);
    }

    #[test]
    fn bbox_around_clamps_poles_and_antimeridian() {
        for (lon, lat) in [
            (11.5756, 89.999),
            (0.0, 90.0),
            (179.999, 48.0),
            (-179.999, -48.0),
        ] {
            let b = bbox_around(lon, lat, 500.0);
            assert!(b.north <= 90.0 && b.south >= -90.0 && b.south < b.north);
            assert!(b.west >= -180.0 && b.east <= 180.0 && b.west < b.east);
        }
    }
}
