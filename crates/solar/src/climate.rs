//! Empirical monthly climate / Typical Meteorological Year (TMY) clear-sky scaling profiles.
//!
//! Calibrates monthly clear-sky beam and diffuse horizontal irradiation against observed/TMY
//! monthly horizontal global irradiation (`H_global`, `kWh/m²/month`) and diffuse-to-global ratio
//! (`Kd = D_h / G_h`, as published by EU JRC PVGIS `MRcalc` and WMO TMY datasets).

use crate::{
    ClearSkyDniInput, SunPositionInput, clear_sky_ghi_and_dni_ineichen, days_from_civil,
    days_in_month, try_get_sun_position,
};
use serde::{Deserialize, Serialize};

const HOUR_MS: f64 = 3_600_000.0;
const HALF_DAY_MS: f64 = 12.0 * HOUR_MS;
const DAY_MS: f64 = 24.0 * HOUR_MS;
const CALIBRATION_STEP_MINUTES: f64 = 15.0;
const MAX_BEAM_SCALE: f64 = 1.5;
const MAX_DIFFUSE_SCALE: f64 = 2.5;

/// Single-month observed/TMY horizontal irradiation summary (`month` in `1..=12`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthlyIrradiationObservation {
    pub month: u8,
    /// Monthly global horizontal irradiation `H(h)_m` in `kWh/m²`.
    pub global_horizontal_kwh_per_m2: f64,
    /// Monthly diffuse-to-global horizontal irradiation fraction `Kd = D_h / G_h` in `[0, 1]`.
    pub diffuse_fraction: f64,
}

/// Calibrated 12-month beam and diffuse scaling factors applied to clear-sky radiation components.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthlyClimateProfile {
    pub source: String,
    /// Jan..Dec (`0..12`) multiplier on clear-sky beam-coupled irradiance (`[0.0, 1.5]`).
    pub beam_scale: [f64; 12],
    /// Jan..Dec (`0..12`) multiplier on clear-sky diffuse sky/ground irradiance (`[0.0, 2.5]`).
    pub diffuse_scale: [f64; 12],
}

impl MonthlyClimateProfile {
    /// Identity clear-sky profile (`1.0` beam and `1.0` diffuse across all 12 months).
    pub fn clear_sky() -> Self {
        Self {
            source: "clear-sky".to_string(),
            beam_scale: [1.0; 12],
            diffuse_scale: [1.0; 12],
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.source.trim().is_empty() {
            return Err("climate profile source must not be blank".to_string());
        }
        for (i, &b) in self.beam_scale.iter().enumerate() {
            if !b.is_finite() || !(0.0..=MAX_BEAM_SCALE).contains(&b) {
                return Err(format!(
                    "climate beam_scale[{}] must be finite in [0, {MAX_BEAM_SCALE}], got {b}",
                    i + 1
                ));
            }
        }
        for (i, &d) in self.diffuse_scale.iter().enumerate() {
            if !d.is_finite() || !(0.0..=MAX_DIFFUSE_SCALE).contains(&d) {
                return Err(format!(
                    "climate diffuse_scale[{}] must be finite in [0, {MAX_DIFFUSE_SCALE}], got {d}",
                    i + 1
                ));
            }
        }
        Ok(())
    }

    /// Return `(beam_scale, diffuse_scale)` for 1-based Gregorian `month` (`1..=12`).
    #[inline]
    pub fn factors_for_month(&self, month: u8) -> Result<(f64, f64), String> {
        if !(1..=12).contains(&month) {
            return Err(format!("month must be in 1..=12, got {month}"));
        }
        let idx = usize::from(month - 1);
        Ok((self.beam_scale[idx], self.diffuse_scale[idx]))
    }

    /// Calibrate 12 monthly `(beam_scale, diffuse_scale)` multipliers from monthly global
    /// horizontal irradiation (`kWh/m²`) and diffuse fraction (`Kd`) against OpenSun's
    /// representative-day Ineichen-Perez clear-sky horizontal integral.
    pub fn from_monthly_horizontal(
        source: impl Into<String>,
        observations: &[MonthlyIrradiationObservation],
        lat: f64,
        lon: f64,
        elevation_metres: f64,
        year: i32,
        linke_turbidity: f64,
    ) -> Result<Self, String> {
        let source = source.into();
        if source.trim().is_empty() {
            return Err("climate profile source must not be blank".to_string());
        }
        if !lat.is_finite() || !(-90.0..=90.0).contains(&lat) {
            return Err(format!("latitude out of range [-90, 90]: {lat}"));
        }
        if !lon.is_finite() || !(-180.0..=180.0).contains(&lon) {
            return Err(format!("longitude out of range [-180, 180]: {lon}"));
        }
        if observations.len() != 12 {
            return Err(format!(
                "climate profile requires exactly 12 monthly observations, got {}",
                observations.len()
            ));
        }

        let mut seen = [false; 12];
        let mut beam_scale = [1.0_f64; 12];
        let mut diffuse_scale = [1.0_f64; 12];

        for obs in observations {
            if !(1..=12).contains(&obs.month) {
                return Err(format!(
                    "observation month out of range 1..=12: {}",
                    obs.month
                ));
            }
            let idx = usize::from(obs.month - 1);
            if seen[idx] {
                return Err(format!(
                    "duplicate climate observation for month {}",
                    obs.month
                ));
            }
            seen[idx] = true;

            if !obs.global_horizontal_kwh_per_m2.is_finite()
                || obs.global_horizontal_kwh_per_m2 < 0.0
            {
                return Err(format!(
                    "month {} global_horizontal_kwh_per_m2 must be finite and >= 0, got {}",
                    obs.month, obs.global_horizontal_kwh_per_m2
                ));
            }
            if !obs.diffuse_fraction.is_finite() || !(0.0..=1.0).contains(&obs.diffuse_fraction) {
                return Err(format!(
                    "month {} diffuse_fraction must be finite in [0, 1], got {}",
                    obs.month, obs.diffuse_fraction
                ));
            }

            let (clear_beam_kwh, clear_diff_kwh) = clear_sky_monthly_horizontal_kwh(
                lat,
                lon,
                elevation_metres.max(0.0),
                year,
                obs.month,
                linke_turbidity,
            )?;

            let target_diff_kwh = obs.global_horizontal_kwh_per_m2 * obs.diffuse_fraction;
            let target_beam_kwh = (obs.global_horizontal_kwh_per_m2 - target_diff_kwh).max(0.0);

            beam_scale[idx] = if clear_beam_kwh > 1e-3 {
                (target_beam_kwh / clear_beam_kwh).clamp(0.0, MAX_BEAM_SCALE)
            } else {
                1.0
            };
            diffuse_scale[idx] = if clear_diff_kwh > 1e-3 {
                (target_diff_kwh / clear_diff_kwh).clamp(0.0, MAX_DIFFUSE_SCALE)
            } else {
                1.0
            };
        }

        let profile = Self {
            source,
            beam_scale,
            diffuse_scale,
        };
        profile.validate()?;
        Ok(profile)
    }
}

fn clear_sky_monthly_horizontal_kwh(
    lat: f64,
    lon: f64,
    elevation_metres: f64,
    year: i32,
    month: u8,
    linke_turbidity: f64,
) -> Result<(f64, f64), String> {
    let dim = f64::from(days_in_month(year, month));
    let utc_midnight = (days_from_civil(year, month, 15) as f64) * DAY_MS;
    let noon_utc = utc_midnight + HALF_DAY_MS - (lon / 15.0) * HOUR_MS;
    let start = noon_utc - HALF_DAY_MS;
    let end = noon_utc + HALF_DAY_MS;
    let step_ms = CALIBRATION_STEP_MINUTES * 60_000.0;
    let half_step_ms = 0.5 * step_ms;
    let dt_hours = CALIBRATION_STEP_MINUTES / 60.0;

    let mut day_beam_wh = 0.0_f64;
    let mut day_diff_wh = 0.0_f64;
    let mut k = 0_usize;
    loop {
        let t = start + half_step_ms + (k as f64) * step_ms;
        if t >= end {
            break;
        }
        let pos = try_get_sun_position(SunPositionInput {
            latitude: lat,
            longitude: lon,
            timestamp: t,
        })?;
        if pos.altitude > 0.0 {
            let (ghi, dni) = clear_sky_ghi_and_dni_ineichen(ClearSkyDniInput {
                altitude_rad: pos.altitude,
                earth_sun_distance_au: pos.earth_sun_distance_au,
                elevation_metres,
                linke_turbidity,
            })?;
            let beam_h = (dni * pos.altitude.sin()).max(0.0);
            let diff_h = (ghi - beam_h).max(0.0);
            day_beam_wh += beam_h * dt_hours;
            day_diff_wh += diff_h * dt_hours;
        }
        k += 1;
    }

    Ok(((day_beam_wh * dim) / 1000.0, (day_diff_wh * dim) / 1000.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_LINKE_TURBIDITY;

    #[test]
    fn monthly_climate_calibration_reproduces_target_horizontal_irradiation() {
        // Typical Central European (Munich 48.14°N) PVGIS-like monthly GHI (kWh/m²) and Kd ratio.
        let pvgis_munich = [
            (1, 28.0, 0.62),
            (2, 48.0, 0.56),
            (3, 92.0, 0.50),
            (4, 132.0, 0.46),
            (5, 162.0, 0.45),
            (6, 174.0, 0.44),
            (7, 176.0, 0.43),
            (8, 152.0, 0.44),
            (9, 108.0, 0.47),
            (10, 65.0, 0.54),
            (11, 34.0, 0.63),
            (12, 23.0, 0.66),
        ]
        .map(|(month, ghi, kd)| MonthlyIrradiationObservation {
            month,
            global_horizontal_kwh_per_m2: ghi,
            diffuse_fraction: kd,
        });

        let profile = MonthlyClimateProfile::from_monthly_horizontal(
            "EU JRC PVGIS-SARAH3",
            &pvgis_munich,
            48.1372,
            11.5756,
            515.0,
            2026,
            DEFAULT_LINKE_TURBIDITY,
        )
        .unwrap();

        for obs in &pvgis_munich {
            let (b_scale, d_scale) = profile.factors_for_month(obs.month).unwrap();
            assert!(
                b_scale < 0.85,
                "cloudy European month {} must attenuate clear-sky beam ({b_scale})",
                obs.month
            );
            assert!(d_scale > 0.5 && d_scale <= MAX_DIFFUSE_SCALE);
            let (clear_b, clear_d) = clear_sky_monthly_horizontal_kwh(
                48.1372,
                11.5756,
                515.0,
                2026,
                obs.month,
                DEFAULT_LINKE_TURBIDITY,
            )
            .unwrap();
            let reconstructed = clear_b * b_scale + clear_d * d_scale;
            assert!(
                (reconstructed - obs.global_horizontal_kwh_per_m2).abs() < 1e-9,
                "month {} reconstructed GHI ({reconstructed}) != target ({})",
                obs.month,
                obs.global_horizontal_kwh_per_m2
            );
        }
    }
}
