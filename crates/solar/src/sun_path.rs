//! Topocentric sun-path trajectory arcs (active day, summer solstice, winter solstice)
//! with sub-second bisected geometric sunrise and sunset timestamps.

use crate::{SunPositionInput, civil_from_days, days_from_civil, try_get_sun_position};
use serde::{Deserialize, Serialize};

const HOUR_MS: f64 = 3_600_000.0;
const HALF_DAY_MS: f64 = 12.0 * HOUR_MS;
const DAY_MS: f64 = 24.0 * HOUR_MS;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SunPathSample {
    pub timestamp_ms: f64,
    pub azimuth_rad: f64,
    pub altitude_rad: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SunPathDayArc {
    /// Above-horizon samples ordered chronologically across the 24 h solar day.
    pub samples: Vec<SunPathSample>,
    pub sunrise_ms: Option<f64>,
    pub solar_noon_ms: f64,
    pub peak_altitude_rad: f64,
    pub sunset_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SunPathDiagram {
    pub current: SunPathSample,
    pub active_day: SunPathDayArc,
    pub summer_solstice: SunPathDayArc,
    pub winter_solstice: SunPathDayArc,
}

fn bisect_horizon_crossing(
    lat: f64,
    lon: f64,
    mut t_lo: f64,
    mut t_hi: f64,
) -> Result<SunPathSample, String> {
    let mut alt_lo = try_get_sun_position(SunPositionInput {
        latitude: lat,
        longitude: lon,
        timestamp: t_lo,
    })?
    .altitude;
    for _ in 0..20 {
        let mid = 0.5 * (t_lo + t_hi);
        let alt_mid = try_get_sun_position(SunPositionInput {
            latitude: lat,
            longitude: lon,
            timestamp: mid,
        })?
        .altitude;
        if (alt_lo <= 0.0 && alt_mid <= 0.0) || (alt_lo > 0.0 && alt_mid > 0.0) {
            t_lo = mid;
            alt_lo = alt_mid;
        } else {
            t_hi = mid;
        }
    }
    let t = 0.5 * (t_lo + t_hi);
    let pos = try_get_sun_position(SunPositionInput {
        latitude: lat,
        longitude: lon,
        timestamp: t,
    })?;
    Ok(SunPathSample {
        timestamp_ms: t,
        azimuth_rad: pos.azimuth,
        altitude_rad: pos.altitude,
    })
}

fn compute_day_arc_for_noon(
    lat: f64,
    lon: f64,
    approx_noon_ms: f64,
    step_minutes: f64,
) -> Result<SunPathDayArc, String> {
    let start = approx_noon_ms - HALF_DAY_MS;
    let end = approx_noon_ms + HALF_DAY_MS;
    let step_ms = step_minutes * 60_000.0;
    let steps = ((end - start) / step_ms).ceil() as usize;

    let mut samples = Vec::new();
    let mut sunrise_ms = None;
    let mut sunset_ms = None;
    let mut solar_noon_ms = approx_noon_ms;
    let mut peak_altitude_rad = f64::NEG_INFINITY;

    let mut prev: Option<SunPathSample> = None;
    for k in 0..=steps {
        let t = (start + (k as f64) * step_ms).min(end);
        let pos = try_get_sun_position(SunPositionInput {
            latitude: lat,
            longitude: lon,
            timestamp: t,
        })?;
        let curr = SunPathSample {
            timestamp_ms: t,
            azimuth_rad: pos.azimuth,
            altitude_rad: pos.altitude,
        };
        if curr.altitude_rad > peak_altitude_rad {
            peak_altitude_rad = curr.altitude_rad;
            solar_noon_ms = t;
        }
        if let Some(p) = prev {
            if p.altitude_rad <= 0.0 && curr.altitude_rad > 0.0 && sunrise_ms.is_none() {
                let crossing =
                    bisect_horizon_crossing(lat, lon, p.timestamp_ms, curr.timestamp_ms)?;
                sunrise_ms = Some(crossing.timestamp_ms);
                samples.push(crossing);
            } else if p.altitude_rad > 0.0 && curr.altitude_rad <= 0.0 && sunset_ms.is_none() {
                let crossing =
                    bisect_horizon_crossing(lat, lon, p.timestamp_ms, curr.timestamp_ms)?;
                sunset_ms = Some(crossing.timestamp_ms);
                samples.push(crossing);
            }
        }
        if curr.altitude_rad > 0.0 {
            samples.push(curr);
        }
        prev = Some(curr);
    }

    Ok(SunPathDayArc {
        samples,
        sunrise_ms,
        solar_noon_ms,
        peak_altitude_rad,
        sunset_ms,
    })
}

/// Compute the active day's solar trajectory alongside June/December solstice reference arcs.
pub fn compute_sun_path_diagram(
    lat: f64,
    lon: f64,
    timestamp_ms: f64,
    step_minutes: f64,
) -> Result<SunPathDiagram, String> {
    if !step_minutes.is_finite() || !(1.0..=60.0).contains(&step_minutes) {
        return Err(format!(
            "step_minutes must be finite in [1, 60], got {step_minutes}"
        ));
    }
    let current_pos = try_get_sun_position(SunPositionInput {
        latitude: lat,
        longitude: lon,
        timestamp: timestamp_ms,
    })?;
    let current = SunPathSample {
        timestamp_ms,
        azimuth_rad: current_pos.azimuth,
        altitude_rad: current_pos.altitude,
    };

    let shift_ms = (lon / 15.0) * HOUR_MS;
    let local_days = ((timestamp_ms + shift_ms) / DAY_MS).floor() as i64;
    let active_noon = (local_days as f64) * DAY_MS + HALF_DAY_MS - shift_ms;

    let (year, _, _) = civil_from_days(local_days);
    let jun_noon = (days_from_civil(year, 6, 21) as f64) * DAY_MS + HALF_DAY_MS - shift_ms;
    let dec_noon = (days_from_civil(year, 12, 21) as f64) * DAY_MS + HALF_DAY_MS - shift_ms;

    let (summer_noon, winter_noon) = if lat >= 0.0 {
        (jun_noon, dec_noon)
    } else {
        (dec_noon, jun_noon)
    };

    Ok(SunPathDiagram {
        current,
        active_day: compute_day_arc_for_noon(lat, lon, active_noon, step_minutes)?,
        summer_solstice: compute_day_arc_for_noon(lat, lon, summer_noon, step_minutes)?,
        winter_solstice: compute_day_arc_for_noon(lat, lon, winter_noon, step_minutes)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn munich_solstice_arcs_and_polar_midnight_sun() {
        let ts = 1_782_043_200_000.0; // 2026-06-21T12:00:00Z
        let diag = compute_sun_path_diagram(48.1372, 11.5756, ts, 10.0).unwrap();
        let sr = diag.active_day.sunrise_ms.expect("Munich June sunrise");
        let ss = diag.active_day.sunset_ms.expect("Munich June sunset");
        assert!(sr < diag.active_day.solar_noon_ms && diag.active_day.solar_noon_ms < ss);
        assert!(
            diag.summer_solstice.peak_altitude_rad > diag.winter_solstice.peak_altitude_rad + 0.7,
            "summer peak must exceed winter peak by ~47 deg"
        );
        assert!(diag.active_day.samples.first().unwrap().altitude_rad.abs() < 1e-3);

        // Tromsø (69.65°N) midnight sun on June 21: continuous 24h above horizon
        let polar = compute_sun_path_diagram(69.65, 18.96, ts, 15.0).unwrap();
        assert!(polar.active_day.sunrise_ms.is_none());
        assert!(polar.active_day.sunset_ms.is_none());
        assert!(!polar.active_day.samples.is_empty());
    }
}
