//! Clear-sky direct beam irradiance (Ineichen & Perez 2002, Solar Energy 73(3), 151–157
//! and Erratum 73(4), 312; Kasten & Young 1989) and oriented-surface incidence physics.

use crate::{ApparentAltitudeOptions, EnuVector, apparent_altitude};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const RAD: f64 = 180.0 / PI;

/// IAU 2015 Resolution B3 nominal total solar irradiance at 1 AU, W/m².
pub const SOLAR_CONSTANT_WM2: f64 = 1361.0;

/// Typical clear mid-latitude atmosphere Linke turbidity factor at air mass 2.
pub const DEFAULT_LINKE_TURBIDITY: f64 = 3.0;

/// Dimensionless directional cosine threshold matching `EPS_DIR` (`1e-12`):
/// grazing angles at or below this threshold (e.g. `cos(π/2) ≈ 6.12e-17`) self-shade.
pub const SELF_SHADE_COS_EPS: f64 = 1e-12;

/// Outward orientation of a planar receiving surface (ground, facade, roof, PV).
///  - `tilt_rad`: angle from horizontal in radians (`0` = horizontal up, `π/2` = vertical wall, `[0, π]`).
///  - `azimuth_rad`: outward normal azimuth in radians (`0` = North, `π/2` = East, `π` = South, clockwise).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceOrientation {
    pub tilt_rad: f64,
    pub azimuth_rad: f64,
}

pub const HORIZONTAL_SURFACE: SurfaceOrientation = SurfaceOrientation {
    tilt_rad: 0.0,
    azimuth_rad: 0.0,
};

fn validate_surface(surface: SurfaceOrientation) -> Result<(), String> {
    if !surface.tilt_rad.is_finite() || surface.tilt_rad < 0.0 || surface.tilt_rad > PI {
        return Err(format!(
            "surface.tilt_rad must be finite in [0, π], got {}",
            surface.tilt_rad
        ));
    }
    if !surface.azimuth_rad.is_finite() {
        return Err(format!(
            "surface.azimuth_rad must be finite radians, got {}",
            surface.azimuth_rad
        ));
    }
    Ok(())
}

/// Outward unit normal vector of `surface` in local East-North-Up coordinates.
pub fn surface_normal_enu(surface: SurfaceOrientation) -> Result<EnuVector, String> {
    validate_surface(surface)?;
    let sin_tilt = surface.tilt_rad.sin();
    Ok(EnuVector {
        e: sin_tilt * surface.azimuth_rad.sin(),
        n: sin_tilt * surface.azimuth_rad.cos(),
        u: surface.tilt_rad.cos(),
    })
}

/// Signed cosine of the solar angle of incidence `cos(θ_i) = s_ENU · n_ENU` in `[-1, 1]`.
pub fn surface_cos_incidence(
    altitude_rad: f64,
    azimuth_rad: f64,
    surface: Option<SurfaceOrientation>,
) -> Result<f64, String> {
    if !altitude_rad.is_finite() || !azimuth_rad.is_finite() {
        return Err("sun altitude_rad and azimuth_rad must be finite radians".to_string());
    }
    let s = surface.unwrap_or(HORIZONTAL_SURFACE);
    validate_surface(s)?;
    if s.tilt_rad == 0.0 {
        return Ok(altitude_rad.sin());
    }
    Ok(altitude_rad.cos() * s.tilt_rad.sin() * (azimuth_rad - s.azimuth_rad).cos()
        + altitude_rad.sin() * s.tilt_rad.cos())
}

/// Extraterrestrial normal solar irradiance `E_0n = E_sc / R²` in W/m².
pub fn extraterrestrial_normal_irradiance(earth_sun_distance_au: f64) -> Result<f64, String> {
    if !earth_sun_distance_au.is_finite() || earth_sun_distance_au <= 0.0 {
        return Err(format!(
            "earth_sun_distance_au must be finite and > 0, got {earth_sun_distance_au}"
        ));
    }
    Ok(SOLAR_CONSTANT_WM2 / (earth_sun_distance_au * earth_sun_distance_au))
}

/// Standard atmosphere pressure ratio `p(h) / p(0)` (ICAO / `pvlib.atmosphere.alt2pres` polynomial).
/// Exactly `1.0` at `elevation_metres == 0.0`.
pub fn pressure_ratio_from_elevation(elevation_metres: f64) -> Result<f64, String> {
    if !elevation_metres.is_finite() {
        return Err(format!(
            "elevation_metres must be finite, got {elevation_metres}"
        ));
    }
    if elevation_metres == 0.0 {
        return Ok(1.0);
    }
    let p0 = 100.0 * (44_331.514_f64 / 11_880.516_f64).powf(1.0 / 0.190_263_2);
    let term = ((44_331.514 - elevation_metres) / 11_880.516).max(0.0);
    let ph = 100.0 * term.powf(1.0 / 0.190_263_2);
    Ok((ph / p0).max(0.0))
}

/// Relative optical air mass at sea level, Kasten & Young (1989) eq. (3).
pub fn air_mass_kasten_young(apparent_altitude_rad: f64) -> Result<f64, String> {
    if !apparent_altitude_rad.is_finite() {
        return Err(format!(
            "apparent_altitude_rad must be finite radians, got {apparent_altitude_rad}"
        ));
    }
    if apparent_altitude_rad < 0.0 {
        return Ok(f64::INFINITY);
    }
    let clamped = apparent_altitude_rad.min(PI / 2.0);
    let deg = clamped * RAD;
    Ok(1.0 / (clamped.sin() + 0.50572 * (deg + 6.07995).powf(-1.6364)))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClearSkyDniInput {
    pub altitude_rad: f64,
    pub earth_sun_distance_au: f64,
    pub elevation_metres: f64,
    pub linke_turbidity: f64,
}

impl Default for ClearSkyDniInput {
    fn default() -> Self {
        Self {
            altitude_rad: 0.0,
            earth_sun_distance_au: 1.0,
            elevation_metres: 0.0,
            linke_turbidity: DEFAULT_LINKE_TURBIDITY,
        }
    }
}

fn validate_clear_sky_input(input: &ClearSkyDniInput) -> Result<(f64, f64), String> {
    if !input.altitude_rad.is_finite() {
        return Err(format!("altitude_rad must be finite, got {}", input.altitude_rad));
    }
    if !input.linke_turbidity.is_finite() || input.linke_turbidity < 1.0 {
        return Err(format!(
            "linke_turbidity must be finite and >= 1, got {}",
            input.linke_turbidity
        ));
    }
    let e0n = extraterrestrial_normal_irradiance(input.earth_sun_distance_au)?;
    let p_ratio = pressure_ratio_from_elevation(input.elevation_metres)?;
    Ok((e0n, p_ratio))
}

fn absolute_air_mass(altitude_rad: f64, p_ratio: f64) -> Result<f64, String> {
    let opts = ApparentAltitudeOptions {
        pressure_hpa: 1013.25 * p_ratio,
        ..Default::default()
    };
    let app_alt = (PI / 2.0).min(altitude_rad.max(apparent_altitude(altitude_rad, opts)));
    let am_rel = air_mass_kasten_young(app_alt)?;
    Ok(am_rel * p_ratio)
}

/// Clear-sky Global Horizontal Irradiance (GHI) in W/m², Ineichen & Perez (2002) eq. (7) + Erratum 73(4) p. 312.
pub fn clear_sky_ghi_ineichen(input: ClearSkyDniInput) -> Result<f64, String> {
    let (e0n, p_ratio) = validate_clear_sky_input(&input)?;
    if input.altitude_rad <= 0.0 {
        return Ok(0.0);
    }
    let am_abs = absolute_air_mass(input.altitude_rad, p_ratio)?;
    let h = input.elevation_metres;
    let fh1 = (-h / 8000.0).exp();
    let fh2 = (-h / 1250.0).exp();
    let cg1 = 5.09e-5 * h + 0.868;
    let cg2 = 3.92e-5 * h + 0.0387;
    let ghci = cg1
        * e0n
        * input.altitude_rad.sin()
        * (-cg2 * am_abs * (fh1 + fh2 * (input.linke_turbidity - 1.0))).exp()
        * (0.01 * am_abs.powf(1.8)).exp();
    Ok(ghci.max(0.0))
}

/// Clear-sky Direct Normal Irradiance (DNI) in W/m², Ineichen & Perez (2002) eq. (8)–(9) + Erratum 73(4) p. 312,
/// using pressure-corrected absolute air mass `AM_a = AM_r * (p(h)/p0)` and the empirical `bnci_2` GHI cap.
pub fn clear_sky_direct_normal_irradiance(input: ClearSkyDniInput) -> Result<f64, String> {
    let (e0n, p_ratio) = validate_clear_sky_input(&input)?;
    if input.altitude_rad <= 0.0 {
        return Ok(0.0);
    }
    let am_abs = absolute_air_mass(input.altitude_rad, p_ratio)?;
    let h = input.elevation_metres;
    let tl = input.linke_turbidity;
    let fh1 = (-h / 8000.0).exp();
    let fh2 = (-h / 1250.0).exp();
    let cg1 = 5.09e-5 * h + 0.868;
    let cg2 = 3.92e-5 * h + 0.0387;
    let sin_alt = input.altitude_rad.sin();

    let ghci = (cg1
        * e0n
        * sin_alt
        * (-cg2 * am_abs * (fh1 + fh2 * (tl - 1.0))).exp()
        * (0.01 * am_abs.powf(1.8)).exp())
    .max(0.0);

    let b = 0.664 + 0.163 / fh1;
    let bnci = b * e0n * (-0.09 * am_abs * (tl - 1.0)).exp();

    // Ineichen & Perez (2002) p. 157 eq. (9) empirical clear-sky GHI cap `B_ncI,2`.
    let multiplier = (1.0 - (0.1 - 0.2 * (-tl).exp()) / (0.1 + 0.882 / fh1)).max(0.0);
    let bnci_2 = ghci * multiplier / sin_alt;

    Ok(e0n.min(bnci.min(bnci_2)).max(0.0))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaneOfArrayIrradianceInput {
    pub altitude_rad: f64,
    pub azimuth_rad: f64,
    pub attenuation: f64,
    pub surface: Option<SurfaceOrientation>,
    pub earth_sun_distance_au: f64,
    pub elevation_metres: f64,
    pub linke_turbidity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaneOfArrayIrradiance {
    pub dni_wm2: f64,
    pub cos_incidence: f64,
    pub poa_direct_wm2: f64,
}

/// Direct-beam irradiance on an arbitrarily oriented planar surface.
pub fn plane_of_array_direct_irradiance(
    input: PlaneOfArrayIrradianceInput,
) -> Result<PlaneOfArrayIrradiance, String> {
    if !input.attenuation.is_finite() || input.attenuation < 0.0 || input.attenuation > 1.0 {
        return Err(format!("attenuation must be in [0, 1], got {}", input.attenuation));
    }
    let cos_incidence = surface_cos_incidence(input.altitude_rad, input.azimuth_rad, input.surface)?;
    let dni_wm2 = clear_sky_direct_normal_irradiance(ClearSkyDniInput {
        altitude_rad: input.altitude_rad,
        earth_sun_distance_au: input.earth_sun_distance_au,
        elevation_metres: input.elevation_metres,
        linke_turbidity: input.linke_turbidity,
    })?;
    let poa_direct_wm2 = if input.altitude_rad <= 0.0 || cos_incidence <= SELF_SHADE_COS_EPS {
        0.0
    } else {
        input.attenuation * dni_wm2 * cos_incidence
    };
    Ok(PlaneOfArrayIrradiance {
        dni_wm2,
        cos_incidence,
        poa_direct_wm2,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SunPositionInput, get_sun_position};

    const DEG: f64 = PI / 180.0;

    #[test]
    fn surface_normals_and_grazing_self_shading() {
        let n_horiz = surface_normal_enu(HORIZONTAL_SURFACE).unwrap();
        assert_eq!(n_horiz, EnuVector { e: 0.0, n: 0.0, u: 1.0 });

        let south_wall = SurfaceOrientation {
            tilt_rad: PI / 2.0,
            azimuth_rad: PI,
        };
        let cos_s = surface_cos_incidence(30.0 * DEG, PI, Some(south_wall)).unwrap();
        assert!((cos_s - (30.0 * DEG).cos()).abs() < 1e-12);

        // Exact 90 deg grazing on East wall from due-South sun must produce 0 POA irradiance.
        let east_wall = SurfaceOrientation {
            tilt_rad: PI / 2.0,
            azimuth_rad: PI / 2.0,
        };
        let grazing = plane_of_array_direct_irradiance(PlaneOfArrayIrradianceInput {
            altitude_rad: 30.0 * DEG,
            azimuth_rad: PI,
            attenuation: 1.0,
            surface: Some(east_wall),
            earth_sun_distance_au: 1.0,
            elevation_metres: 0.0,
            linke_turbidity: 3.0,
        })
        .unwrap();
        assert_eq!(grazing.poa_direct_wm2, 0.0);
    }

    #[test]
    fn ineichen_perez_pressure_corrected_air_mass_and_ghi_cap() {
        assert_eq!(pressure_ratio_from_elevation(0.0).unwrap(), 1.0);
        let p2000 = pressure_ratio_from_elevation(2000.0).unwrap();
        assert!((p2000 - 0.7846).abs() < 0.002);

        let sea = clear_sky_direct_normal_irradiance(ClearSkyDniInput {
            altitude_rad: 15.0 * DEG,
            earth_sun_distance_au: 1.0,
            elevation_metres: 0.0,
            linke_turbidity: 3.0,
        })
        .unwrap();
        let elev_2000 = clear_sky_direct_normal_irradiance(ClearSkyDniInput {
            altitude_rad: 15.0 * DEG,
            earth_sun_distance_au: 1.0,
            elevation_metres: 2000.0,
            linke_turbidity: 3.0,
        })
        .unwrap();
        // At 2000 m, reduced pressure optical air mass raises low-sun DNI substantially (~110+ W/m²).
        assert!(elev_2000 - sea > 100.0, "expected substantial altitude gain, got {sea} vs {elev_2000}");

        // High-altitude clean-sky cap: DNI * sin(alt) <= GHI and DNI <= E_0n even at 6500 m, T_L = 1.05.
        let extreme = ClearSkyDniInput {
            altitude_rad: 60.0 * DEG,
            earth_sun_distance_au: 1.0,
            elevation_metres: 6500.0,
            linke_turbidity: 1.05,
        };
        let dni_ext = clear_sky_direct_normal_irradiance(extreme).unwrap();
        let ghi_ext = clear_sky_ghi_ineichen(extreme).unwrap();
        assert!(dni_ext <= SOLAR_CONSTANT_WM2);
        assert!(dni_ext * (60.0 * DEG).sin() <= ghi_ext + 1e-9);

        let jan = get_sun_position(SunPositionInput {
            latitude: 0.0,
            longitude: 0.0,
            timestamp: 1_704_283_200_000.0,
        });
        let jul = get_sun_position(SunPositionInput {
            latitude: 0.0,
            longitude: 0.0,
            timestamp: 1_720_180_800_000.0,
        });
        assert!(
            extraterrestrial_normal_irradiance(jan.earth_sun_distance_au).unwrap()
                > extraterrestrial_normal_irradiance(jul.earth_sun_distance_au).unwrap()
        );
    }
}
