//! Topocentric solar position (NREL SPA, Reda & Andreas 2008) and clear-sky direct beam irradiance.
//!
//! Conventions:
//!  - `latitude`/`longitude` are WGS84 DEGREES (the only degree-valued inputs).
//!    Latitude must lie in [-90, 90]; any finite longitude is accepted and wrapped.
//!  - `timestamp` is UTC epoch milliseconds (`f64`).
//!  - `azimuth` is RADIANS, 0 = geographic North, increasing clockwise, range `[0, 2π)`.
//!  - `altitude` is RADIANS above the geometric horizon, GEOMETRIC (no refraction).
//!  - `earth_sun_distance_au` is astronomical units (AU) from VSOP87 R0..R4.

pub mod climate;
pub mod irradiance;
pub mod spa_tables;
pub mod sun_path;

pub use climate::{MonthlyClimateProfile, MonthlyIrradiationObservation};
pub use irradiance::{
    ClearSkyDniInput, DEFAULT_ALBEDO, DEFAULT_LINKE_TURBIDITY, DEFAULT_PV_SYSTEM_LOSS,
    GlobalTiltedIrradiance, GlobalTiltedIrradianceInput, HORIZONTAL_SURFACE,
    PlaneOfArrayIrradiance, PlaneOfArrayIrradianceInput, PreparedClearSkyGti, PvSpec,
    SELF_SHADE_COS_EPS, SOLAR_CONSTANT_WM2, SurfaceOrientation, air_mass_kasten_young,
    clear_sky_dhi_ineichen, clear_sky_direct_normal_irradiance, clear_sky_ghi_and_dni_ineichen,
    clear_sky_ghi_ineichen, extraterrestrial_normal_irradiance, global_tilted_irradiance,
    plane_of_array_direct_irradiance, pressure_ratio_from_elevation,
    pv_yield_kwh_from_irradiation_wh, surface_cos_incidence, surface_normal_enu,
};
pub use sun_path::{SunPathDayArc, SunPathDiagram, SunPathSample, compute_sun_path_diagram};

use serde::{Deserialize, Serialize};
use spa_tables::{
    B0, B1, L0, L1, L2, L3, L4, L5, NUTATION_ABCD, NUTATION_YTERMS, R0, R1, R2, R3, R4,
};
use std::f64::consts::PI;

const DEG: f64 = PI / 180.0;
const RAD: f64 = 180.0 / PI;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SunPositionInput {
    pub latitude: f64,
    pub longitude: f64,
    pub timestamp: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EnuVector {
    pub e: f64,
    pub n: f64,
    pub u: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EcefVector {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SunPosition {
    pub azimuth: f64,
    pub altitude: f64,
    #[serde(rename = "earthSunDistanceAU")]
    pub earth_sun_distance_au: f64,
    #[serde(rename = "directionENU")]
    pub direction_enu: EnuVector,
    #[serde(rename = "directionECEF")]
    pub direction_ecef: EcefVector,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ApparentAltitudeOptions {
    pub pressure_hpa: f64,
    pub temperature_c: f64,
    pub atmos_refract_deg: f64,
}

impl Default for ApparentAltitudeOptions {
    fn default() -> Self {
        Self {
            pressure_hpa: 1013.25,
            temperature_c: 12.0,
            atmos_refract_deg: 0.5667,
        }
    }
}

fn periodic(table: &[[f64; 3]], jme: f64) -> f64 {
    let mut s = 0.0;
    for &[a, b, c] in table {
        s += a * (b + c * jme).cos();
    }
    s
}

fn poly(tables: &[&[[f64; 3]]], jme: f64) -> f64 {
    let mut s = 0.0;
    for table in tables.iter().rev() {
        s = s * jme + periodic(table, jme);
    }
    s / 1e8
}

fn wrap360(d: f64) -> f64 {
    let r = d % 360.0;
    if r < 0.0 { r + 360.0 } else { r }
}

pub const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's `days_from_civil`: days since `1970-01-01` for Gregorian `(year, month, day)`.
pub const fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Howard Hinnant's `civil_from_days`: Gregorian `(year, month, day)` from days since `1970-01-01`.
pub const fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u8, d as u8)
}

/// Minimum supported temporal integration step (`1/60` min = `1 s`), preventing sub-millisecond rounding loops.
pub const MIN_TEMPORAL_INTERVAL_MINUTES: f64 = 1.0 / 60.0;

/// Maximum samples permitted in a single temporal integration window (`366` days at 5-minute cadence).
pub const MAX_TEMPORAL_SAMPLES: usize = 105_408;

/// Convert UTC epoch milliseconds to `(year, month)` (month 1..=12).
pub fn utc_year_month(timestamp_ms: f64) -> (i32, i32) {
    let days = (timestamp_ms / 86_400_000.0).floor() as i64;
    let (year, month, _) = civil_from_days(days);
    (year, i32::from(month))
}

/// Deterministic UTC day-of-year (`1..=366`) from UTC epoch milliseconds.
pub fn utc_day_of_year(timestamp_ms: f64) -> u16 {
    if !timestamp_ms.is_finite() {
        return 1;
    }
    let days_f = (timestamp_ms / 86_400_000.0).floor();
    // Clamp well inside i64 civil calendar bounds (-1_000_000..=1_000_000 years) to avoid overflow.
    if !(-400_000_000.0..=400_000_000.0).contains(&days_f) {
        return 1;
    }
    let days = days_f as i64;
    let (year, _, _) = civil_from_days(days);
    let jan1 = days_from_civil(year, 1, 1);
    (days - jan1 + 1) as u16
}

/// ΔT = TT − UT1 in seconds, Espenak & Meeus polynomial expressions (NASA GSFC).
pub fn delta_t(year: i32, month: i32) -> f64 {
    let yf = year as f64;
    let y = yf + (month as f64 - 0.5) / 12.0;
    if year >= 2150 {
        return -20.0 + 32.0 * ((y - 1820.0) / 100.0).powi(2);
    }
    if year >= 2050 {
        return -20.0 + 32.0 * ((y - 1820.0) / 100.0).powi(2) - 0.5628 * (2150.0 - y);
    }
    if year >= 2005 {
        let t = y - 2000.0;
        return 62.92 + 0.32217 * t + 0.005589 * t * t;
    }
    if year >= 1986 {
        let t = y - 2000.0;
        return 63.86 + 0.3345 * t - 0.060374 * t.powi(2)
            + 0.0017275 * t.powi(3)
            + 0.000651814 * t.powi(4)
            + 0.00002373599 * t.powi(5);
    }
    if year >= 1961 {
        let t = y - 1975.0;
        return 45.45 + 1.067 * t - t.powi(2) / 260.0 - t.powi(3) / 718.0;
    }
    if year >= 1941 {
        let t = y - 1950.0;
        return 29.07 + 0.407 * t - t.powi(2) / 233.0 + t.powi(3) / 2547.0;
    }
    if year >= 1920 {
        let t = y - 1920.0;
        return 21.20 + 0.84493 * t - 0.0761 * t.powi(2) + 0.0020936 * t.powi(3);
    }
    if year >= 1900 {
        let t = y - 1900.0;
        return -2.79 + 1.494119 * t - 0.0598939 * t.powi(2) + 0.0061966 * t.powi(3)
            - 0.000197 * t.powi(4);
    }
    -20.0 + 32.0 * ((y - 1820.0) / 100.0).powi(2)
}

struct Geocentric {
    alpha: f64,
    delta: f64,
    nu: f64,
    radius: f64,
}

fn geocentric(timestamp: f64) -> Geocentric {
    let jd = timestamp / 86_400_000.0 + 2_440_587.5;
    let (year, month) = utc_year_month(timestamp);
    let jde = jd + delta_t(year, month) / 86_400.0;
    let jc = (jd - 2_451_545.0) / 36_525.0;
    let jce = (jde - 2_451_545.0) / 36_525.0;
    let jme = jce / 10.0;

    let l_deg = wrap360(poly(&[L0, L1, L2, L3, L4, L5], jme) * RAD);
    let b_deg = poly(&[B0, B1], jme) * RAD;
    let radius = poly(&[R0, R1, R2, R3, R4], jme);

    let theta = wrap360(l_deg + 180.0);
    let beta = -b_deg;

    let x = [
        297.85036 + 445267.111480 * jce - 0.0019142 * jce.powi(2) + jce.powi(3) / 189474.0,
        357.52772 + 35999.050340 * jce - 0.0001603 * jce.powi(2) - jce.powi(3) / 300000.0,
        134.96298 + 477198.867398 * jce + 0.0086972 * jce.powi(2) + jce.powi(3) / 56250.0,
        93.27191 + 483202.017538 * jce - 0.0036825 * jce.powi(2) + jce.powi(3) / 327270.0,
        125.04452 - 1934.136261 * jce + 0.0020708 * jce.powi(2) + jce.powi(3) / 450000.0,
    ];
    let mut dpsi = 0.0;
    let mut deps = 0.0;
    for (i, y_term) in NUTATION_YTERMS.iter().enumerate() {
        let [a, b, c, dd] = NUTATION_ABCD[i];
        let mut sum = 0.0;
        for j in 0..5 {
            sum += x[j] * (y_term[j] as f64);
        }
        sum *= DEG;
        dpsi += (a + b * jce) * sum.sin();
        deps += (c + dd * jce) * sum.cos();
    }
    dpsi /= 36_000_000.0;
    deps /= 36_000_000.0;

    let u = jme / 10.0;
    let eps0 = 84381.448 - 4680.93 * u - 1.55 * u.powi(2) + 1999.25 * u.powi(3)
        - 51.38 * u.powi(4)
        - 249.67 * u.powi(5)
        - 39.05 * u.powi(6)
        + 7.12 * u.powi(7)
        + 27.87 * u.powi(8)
        + 5.79 * u.powi(9)
        + 2.45 * u.powi(10);
    let eps = eps0 / 3600.0 + deps;

    let lambda = theta + dpsi - 20.4898 / (3600.0 * radius);

    let nu0 = wrap360(
        280.46061837 + 360.98564736629 * (jd - 2_451_545.0) + 0.000387933 * jc.powi(2)
            - jc.powi(3) / 38_710_000.0,
    );
    let nu = nu0 + dpsi * (eps * DEG).cos();

    let lr = lambda * DEG;
    let er = eps * DEG;
    let br = beta * DEG;
    let alpha = wrap360((lr.sin() * er.cos() - br.tan() * er.sin()).atan2(lr.cos()) * RAD);
    let delta = (br.sin() * er.cos() + br.cos() * er.sin() * lr.sin()).asin() * RAD;

    Geocentric {
        alpha,
        delta,
        nu,
        radius,
    }
}

fn topocentric(lat: f64, lon: f64, g: &Geocentric) -> (f64, f64) {
    let phi = lat * DEG;
    let h = wrap360(g.nu + lon - g.alpha) * DEG;
    let delta_r = g.delta * DEG;

    let xi = (8.794 / (3600.0 * g.radius)) * DEG;
    let uu = (0.99664719 * phi.tan()).atan();
    let x_term = uu.cos();
    let y_term = 0.99664719 * uu.sin();
    let d_alpha = (-x_term * xi.sin() * h.sin()).atan2(delta_r.cos() - x_term * xi.sin() * h.cos());
    let delta_prime = ((delta_r.sin() - y_term * xi.sin()) * d_alpha.cos())
        .atan2(delta_r.cos() - x_term * xi.sin() * h.cos());
    let h_prime = h - d_alpha;

    let elevation =
        (phi.sin() * delta_prime.sin() + phi.cos() * delta_prime.cos() * h_prime.cos()).asin();
    let gamma = h_prime
        .sin()
        .atan2(h_prime.cos() * phi.sin() - delta_prime.tan() * phi.cos());
    (wrap360(gamma * RAD + 180.0), elevation * RAD)
}

/// Atmospheric refraction correction (SPA step 3.14.3 / Bennett's formula).
pub fn apparent_altitude(altitude: f64, options: ApparentAltitudeOptions) -> f64 {
    let e0 = altitude * RAD;
    const SUN_RADIUS: f64 = 0.26667;
    if e0 < -(SUN_RADIUS + options.atmos_refract_deg) {
        return altitude;
    }
    let d_e = (options.pressure_hpa / 1010.0) * (283.0 / (273.0 + options.temperature_c)) * 1.02
        / (60.0 * ((e0 + 10.3 / (e0 + 5.11)) * DEG).tan());
    (e0 + d_e) * DEG
}

/// Topocentric sun position. Returns `Err` if latitude is out of `[-90, 90]` or inputs are non-finite.
pub fn try_get_sun_position(input: SunPositionInput) -> Result<SunPosition, String> {
    if !input.latitude.is_finite() || input.latitude < -90.0 || input.latitude > 90.0 {
        return Err(format!(
            "latitude must be a finite value in [-90, 90] degrees, got {}",
            input.latitude
        ));
    }
    if !input.longitude.is_finite() {
        return Err(format!(
            "longitude must be a finite value in degrees, got {}",
            input.longitude
        ));
    }
    if !input.timestamp.is_finite() {
        return Err(format!(
            "timestamp must be finite UTC epoch milliseconds, got {}",
            input.timestamp
        ));
    }

    let g = geocentric(input.timestamp);
    let (az_deg, el_deg) = topocentric(input.latitude, input.longitude, &g);
    let azimuth = az_deg * DEG;
    let altitude = el_deg * DEG;

    let cos_alt = altitude.cos();
    let e = cos_alt * azimuth.sin();
    let n = cos_alt * azimuth.cos();
    let u = altitude.sin();

    let sin_lat = (input.latitude * DEG).sin();
    let cos_lat = (input.latitude * DEG).cos();
    let sin_lon = (input.longitude * DEG).sin();
    let cos_lon = (input.longitude * DEG).cos();

    Ok(SunPosition {
        azimuth,
        altitude,
        earth_sun_distance_au: g.radius,
        direction_enu: EnuVector { e, n, u },
        direction_ecef: EcefVector {
            x: -sin_lon * e - sin_lat * cos_lon * n + cos_lat * cos_lon * u,
            y: cos_lon * e - sin_lat * sin_lon * n + cos_lat * sin_lon * u,
            z: cos_lat * n + sin_lat * u,
        },
    })
}

/// Topocentric sun position (panics on out-of-range/non-finite arguments, matching JS `RangeError`).
pub fn get_sun_position(input: SunPositionInput) -> SunPosition {
    match try_get_sun_position(input) {
        Ok(pos) => pos,
        Err(msg) => panic!("{msg}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conventions_and_vectors() {
        let samples = [
            SunPositionInput {
                latitude: 0.0,
                longitude: 0.0,
                timestamp: 1_710_936_000_000.0,
            },
            SunPositionInput {
                latitude: 69.6492,
                longitude: 18.9553,
                timestamp: 1_718_928_000_000.0,
            },
            SunPositionInput {
                latitude: -33.8688,
                longitude: 151.2093,
                timestamp: 1_734_746_400_000.0,
            },
            SunPositionInput {
                latitude: 47.999,
                longitude: 7.8421,
                timestamp: 1_709_206_200_000.0,
            },
            SunPositionInput {
                latitude: -54.8019,
                longitude: -68.303,
                timestamp: 1_916_323_200_000.0,
            },
            SunPositionInput {
                latitude: 89.5,
                longitude: -170.0,
                timestamp: 2_540_527_200_000.0,
            },
        ];
        for s in samples {
            let p = get_sun_position(s);
            assert!(p.azimuth >= 0.0 && p.azimuth < 2.0 * PI);
            assert!(p.altitude.abs() <= PI / 2.0);
            let enu_norm =
                (p.direction_enu.e.powi(2) + p.direction_enu.n.powi(2) + p.direction_enu.u.powi(2))
                    .sqrt();
            let ecef_norm = (p.direction_ecef.x.powi(2)
                + p.direction_ecef.y.powi(2)
                + p.direction_ecef.z.powi(2))
            .sqrt();
            assert!((enu_norm - 1.0).abs() < 1e-12);
            assert!((ecef_norm - 1.0).abs() < 1e-12);
            assert!((p.direction_enu.u - p.altitude.sin()).abs() < 1e-12);
        }
    }

    #[test]
    fn nrel_spa_appendix_a5_published_example() {
        // 2003-10-17 12:30:30 UTC-7 = 2003-10-17T19:30:30Z = 1066419030000 ms
        let p = get_sun_position(SunPositionInput {
            latitude: 39.742476,
            longitude: -105.1786,
            timestamp: 1_066_419_030_000.0,
        });
        assert!((p.azimuth * RAD - 194.34024).abs() < 0.001);
        let apparent = apparent_altitude(
            p.altitude,
            ApparentAltitudeOptions {
                pressure_hpa: 820.0,
                temperature_c: 11.0,
                ..Default::default()
            },
        ) * RAD;
        assert!((90.0 - apparent - 50.11162).abs() < 0.001);
        assert!((p.earth_sun_distance_au - 0.9965422974).abs() < 1e-6);
    }

    #[test]
    fn delta_t_espenak_meeus() {
        assert!((delta_t(2003, 10) - 64.508).abs() < 0.01);
        assert!((delta_t(2024, 1) - 73.896).abs() < 0.01);
        assert!((delta_t(2050, 1) - 93.085).abs() < 0.01);
        assert!((delta_t(2000, 1) - 63.874).abs() < 0.01);
        assert!((delta_t(2024, 1) - 69.2).abs() < 5.0);
        for year in [1986, 2005, 2050, 2150] {
            assert!((delta_t(year, 1) - delta_t(year - 1, 12)).abs() < 0.25);
        }
    }

    #[test]
    fn rejects_invalid_inputs() {
        assert!(
            try_get_sun_position(SunPositionInput {
                latitude: 91.0,
                longitude: 0.0,
                timestamp: 0.0
            })
            .is_err()
        );
        assert!(
            try_get_sun_position(SunPositionInput {
                latitude: -90.001,
                longitude: 0.0,
                timestamp: 0.0
            })
            .is_err()
        );
        assert!(
            try_get_sun_position(SunPositionInput {
                latitude: f64::NAN,
                longitude: 0.0,
                timestamp: 0.0
            })
            .is_err()
        );
        assert!(
            try_get_sun_position(SunPositionInput {
                latitude: 0.0,
                longitude: f64::INFINITY,
                timestamp: 0.0
            })
            .is_err()
        );
    }
}
