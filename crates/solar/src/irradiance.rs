//! Clear-sky direct beam irradiance (Ineichen & Perez 2002, Solar Energy 73(3), 151–157
//! and Erratum 73(4), 312; Kasten & Young 1989) and oriented-surface incidence physics.

use crate::{ApparentAltitudeOptions, EnuVector, apparent_altitude};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::sync::OnceLock;

const RAD: f64 = 180.0 / PI;

/// IAU 2015 Resolution B3 nominal total solar irradiance at 1 AU, W/m².
pub const SOLAR_CONSTANT_WM2: f64 = 1361.0;

/// Typical clear mid-latitude atmosphere Linke turbidity factor at air mass 2.
pub const DEFAULT_LINKE_TURBIDITY: f64 = 3.0;

/// Dimensionless directional cosine threshold matching `EPS_DIR` (`1e-12`):
/// grazing angles at or below this threshold (e.g. `cos(π/2) ≈ 6.12e-17`) self-shade.
pub const SELF_SHADE_COS_EPS: f64 = 1e-12;

/// Standard urban/grass ground shortwave albedo (Liu & Jordan 1960).
pub const DEFAULT_ALBEDO: f64 = 0.20;

/// Standard NREL PVWatts v5 total system loss fraction (14%: inverter, wiring, soiling, mismatch).
pub const DEFAULT_PV_SYSTEM_LOSS: f64 = 0.14;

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
    Ok(
        altitude_rad.cos() * s.tilt_rad.sin() * (azimuth_rad - s.azimuth_rad).cos()
            + altitude_rad.sin() * s.tilt_rad.cos(),
    )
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
    static SEA_LEVEL_P0: OnceLock<f64> = OnceLock::new();
    if !elevation_metres.is_finite() {
        return Err(format!(
            "elevation_metres must be finite, got {elevation_metres}"
        ));
    }
    if elevation_metres == 0.0 {
        return Ok(1.0);
    }
    let p0 = *SEA_LEVEL_P0
        .get_or_init(|| 100.0 * (44_331.514_f64 / 11_880.516_f64).powf(1.0 / 0.190_263_2));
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
        return Err(format!(
            "altitude_rad must be finite, got {}",
            input.altitude_rad
        ));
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

/// Evaluate `(e0n, ghi_wm2, dni_wm2)` in a single Ineichen-Perez (2002 + Erratum) pass so callers
/// needing both `GHI` and `DNI` (`clear_sky_dhi_ineichen`, `global_tilted_irradiance`) do not
/// recompute pressure ratio, apparent altitude, Kasten-Young air mass, and `ghci` multiple times.
fn clear_sky_ineichen_components(input: ClearSkyDniInput) -> Result<(f64, f64, f64), String> {
    let (e0n, p_ratio) = validate_clear_sky_input(&input)?;
    if input.altitude_rad <= 0.0 {
        return Ok((e0n, 0.0, 0.0));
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
    let dni = e0n.min(bnci.min(bnci_2)).max(0.0);

    Ok((e0n, ghci, dni))
}

/// Clear-sky Global Horizontal Irradiance (GHI) in W/m², Ineichen & Perez (2002) eq. (7) + Erratum 73(4) p. 312.
pub fn clear_sky_ghi_ineichen(input: ClearSkyDniInput) -> Result<f64, String> {
    Ok(clear_sky_ineichen_components(input)?.1)
}

/// Clear-sky `(GHI, DNI)` pair in W/m² evaluated in a single Ineichen-Perez (2002 + Erratum) pass.
pub fn clear_sky_ghi_and_dni_ineichen(input: ClearSkyDniInput) -> Result<(f64, f64), String> {
    let (_, ghi, dni) = clear_sky_ineichen_components(input)?;
    Ok((ghi, dni))
}

/// Clear-sky Direct Normal Irradiance (DNI) in W/m², Ineichen & Perez (2002) eq. (8)–(9) + Erratum 73(4) p. 312,
/// using pressure-corrected absolute air mass `AM_a = AM_r * (p(h)/p0)` and the empirical `bnci_2` GHI cap.
pub fn clear_sky_direct_normal_irradiance(input: ClearSkyDniInput) -> Result<f64, String> {
    Ok(clear_sky_ineichen_components(input)?.2)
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
        return Err(format!(
            "attenuation must be in [0, 1], got {}",
            input.attenuation
        ));
    }
    let cos_incidence =
        surface_cos_incidence(input.altitude_rad, input.azimuth_rad, input.surface)?;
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

/// Clear-sky Diffuse Horizontal Irradiance (DHI) in W/m² satisfying `GHI = DNI * sin(alt) + DHI`.
pub fn clear_sky_dhi_ineichen(input: ClearSkyDniInput) -> Result<f64, String> {
    let (_, ghi, dni) = clear_sky_ineichen_components(input)?;
    if input.altitude_rad <= 0.0 {
        return Ok(0.0);
    }
    Ok((ghi - dni * input.altitude_rad.sin()).max(0.0))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlobalTiltedIrradianceInput {
    pub altitude_rad: f64,
    pub azimuth_rad: f64,
    /// Direct-beam obstacle transmission `τ_beam` in `[0, 1]`.
    pub attenuation: f64,
    pub surface: Option<SurfaceOrientation>,
    /// Horizontal hemispherical sky view factor in `[0, 1]`.
    pub svf_horizontal: f64,
    /// Cosine-weighted tilted-surface sky view factor in `[0, 1]` (`(1 + cos β)/2` unobstructed).
    pub svf_surface: f64,
    /// Ground shortwave albedo `ρ` in `[0, 1]`.
    pub albedo: f64,
    pub earth_sun_distance_au: f64,
    pub elevation_metres: f64,
    pub linke_turbidity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalTiltedIrradiance {
    pub dni_wm2: f64,
    pub ghi_wm2: f64,
    pub dhi_wm2: f64,
    pub cos_incidence: f64,
    pub poa_direct_wm2: f64,
    pub poa_diffuse_circumsolar_wm2: f64,
    pub poa_diffuse_isotropic_wm2: f64,
    pub poa_diffuse_wm2: f64,
    pub poa_reflected_wm2: f64,
    pub gti_wm2: f64,
}

fn validate_unit_fraction(val: f64, name: &str) -> Result<(), String> {
    if !val.is_finite() || !(0.0..=1.0).contains(&val) {
        return Err(format!("{name} must be finite in [0, 1], got {val}"));
    }
    Ok(())
}

/// Precomputed clear-sky Hay & Davies (1980) atmospheric and surface-geometry state for a single
/// solar position, surface orientation, elevation, Linke turbidity, and ground albedo.
///
/// Centralizes Hay-Davies anisotropy, circumsolar transposition, and ground-reflection physics in
/// `opensun-solar` while allowing 2D spatial grids and beam/ambient decompositions to evaluate
/// many `(attenuation, svf_horizontal, svf_surface)` tuples without repeating Ineichen-Perez math.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreparedClearSkyGti {
    above_horizon: bool,
    sin_alt: f64,
    cos_incidence: f64,
    cos_pos: f64,
    rb: f64,
    ground_vf: f64,
    albedo: f64,
    dni_wm2: f64,
    ghi_wm2: f64,
    dhi_wm2: f64,
    ai: f64,
}

impl PreparedClearSkyGti {
    /// Validate inputs and precompute clear-sky Ineichen-Perez + Hay-Davies geometric terms.
    pub fn prepare(
        altitude_rad: f64,
        azimuth_rad: f64,
        surface: Option<SurfaceOrientation>,
        albedo: f64,
        earth_sun_distance_au: f64,
        elevation_metres: f64,
        linke_turbidity: f64,
    ) -> Result<Self, String> {
        validate_unit_fraction(albedo, "albedo")?;
        let cos_incidence = surface_cos_incidence(altitude_rad, azimuth_rad, surface)?;
        let (e0n, ghi_wm2, dni_wm2) = clear_sky_ineichen_components(ClearSkyDniInput {
            altitude_rad,
            earth_sun_distance_au,
            elevation_metres,
            linke_turbidity,
        })?;
        if altitude_rad <= 0.0 {
            return Ok(Self {
                above_horizon: false,
                sin_alt: 0.0,
                cos_incidence,
                cos_pos: 0.0,
                rb: 0.0,
                ground_vf: 0.0,
                albedo,
                dni_wm2: 0.0,
                ghi_wm2: 0.0,
                dhi_wm2: 0.0,
                ai: 0.0,
            });
        }

        let sin_alt = altitude_rad.sin();
        let dhi_wm2 = (ghi_wm2 - dni_wm2 * sin_alt).max(0.0);
        let ai = (dni_wm2 / e0n).clamp(0.0, 1.0);
        let cos_pos = if cos_incidence <= SELF_SHADE_COS_EPS {
            0.0
        } else {
            cos_incidence
        };
        let tilt_rad = surface.map_or(0.0, |s| s.tilt_rad);
        let rb = if tilt_rad == 0.0 {
            1.0
        } else {
            let min_sin_alt = (5.0 * PI / 180.0).sin();
            cos_pos / sin_alt.max(min_sin_alt)
        };
        let ground_vf = ((1.0 - tilt_rad.cos()) * 0.5).max(0.0);

        Ok(Self {
            above_horizon: true,
            sin_alt,
            cos_incidence,
            cos_pos,
            rb,
            ground_vf,
            albedo,
            dni_wm2,
            ghi_wm2,
            dhi_wm2,
            ai,
        })
    }

    /// Evaluate Hay-Davies [`GlobalTiltedIrradiance`] for given beam transmission and SVFs.
    #[inline]
    pub fn evaluate(
        &self,
        attenuation: f64,
        svf_horizontal: f64,
        svf_surface: f64,
    ) -> Result<GlobalTiltedIrradiance, String> {
        validate_unit_fraction(attenuation, "attenuation")?;
        validate_unit_fraction(svf_horizontal, "svf_horizontal")?;
        validate_unit_fraction(svf_surface, "svf_surface")?;

        if !self.above_horizon {
            return Ok(GlobalTiltedIrradiance {
                dni_wm2: 0.0,
                ghi_wm2: 0.0,
                dhi_wm2: 0.0,
                cos_incidence: self.cos_incidence,
                poa_direct_wm2: 0.0,
                poa_diffuse_circumsolar_wm2: 0.0,
                poa_diffuse_isotropic_wm2: 0.0,
                poa_diffuse_wm2: 0.0,
                poa_reflected_wm2: 0.0,
                gti_wm2: 0.0,
            });
        }

        let poa_direct_wm2 = attenuation * self.dni_wm2 * self.cos_pos;
        let poa_diffuse_circumsolar_wm2 = attenuation * self.dhi_wm2 * self.ai * self.rb;
        let poa_diffuse_isotropic_wm2 = self.dhi_wm2 * (1.0 - self.ai) * svf_surface;
        let poa_diffuse_wm2 = poa_diffuse_circumsolar_wm2 + poa_diffuse_isotropic_wm2;

        let ground_incident_wm2 =
            attenuation * self.dni_wm2 * self.sin_alt + self.dhi_wm2 * svf_horizontal;
        let poa_reflected_wm2 = self.albedo * ground_incident_wm2 * self.ground_vf;
        let gti_wm2 = poa_direct_wm2 + poa_diffuse_wm2 + poa_reflected_wm2;

        Ok(GlobalTiltedIrradiance {
            dni_wm2: self.dni_wm2,
            ghi_wm2: self.ghi_wm2,
            dhi_wm2: self.dhi_wm2,
            cos_incidence: self.cos_incidence,
            poa_direct_wm2,
            poa_diffuse_circumsolar_wm2,
            poa_diffuse_isotropic_wm2,
            poa_diffuse_wm2,
            poa_reflected_wm2,
            gti_wm2,
        })
    }
}

/// Hay & Davies (1980) anisotropic sky + obstacle-masked SVF + shaded-ground albedo
/// Global Tilted Irradiance (`GTI = Direct POA + Circumsolar Diffuse + Isotropic Sky Diffuse + Ground Reflected`).
pub fn global_tilted_irradiance(
    input: GlobalTiltedIrradianceInput,
) -> Result<GlobalTiltedIrradiance, String> {
    validate_unit_fraction(input.attenuation, "attenuation")?;
    validate_unit_fraction(input.svf_horizontal, "svf_horizontal")?;
    validate_unit_fraction(input.svf_surface, "svf_surface")?;

    PreparedClearSkyGti::prepare(
        input.altitude_rad,
        input.azimuth_rad,
        input.surface,
        input.albedo,
        input.earth_sun_distance_au,
        input.elevation_metres,
        input.linke_turbidity,
    )?
    .evaluate(input.attenuation, input.svf_horizontal, input.svf_surface)
}

/// NREL PVWatts v5 linear array specification (`capacity_kwp > 0`, `system_loss_fraction` in `[0, 1)`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PvSpec {
    pub capacity_kwp: f64,
    pub system_loss_fraction: f64,
}

impl Default for PvSpec {
    fn default() -> Self {
        Self {
            capacity_kwp: 1.0,
            system_loss_fraction: DEFAULT_PV_SYSTEM_LOSS,
        }
    }
}

/// Convert integrated plane-of-array Global Tilted Irradiation (`Wh/m²`) into net AC PV yield (`kWh`)
/// using NREL PVWatts v5 STC scaling (`1000 W/m²` nominal irradiance) and `system_loss_fraction`.
pub fn pv_yield_kwh_from_irradiation_wh(gti_wh_per_m2: f64, spec: PvSpec) -> Result<f64, String> {
    if !gti_wh_per_m2.is_finite() || gti_wh_per_m2 < 0.0 {
        return Err(format!(
            "gti_wh_per_m2 must be finite and >= 0, got {gti_wh_per_m2}"
        ));
    }
    if !spec.capacity_kwp.is_finite() || spec.capacity_kwp <= 0.0 {
        return Err(format!(
            "capacity_kwp must be finite and > 0, got {}",
            spec.capacity_kwp
        ));
    }
    if !spec.system_loss_fraction.is_finite() || !(0.0..1.0).contains(&spec.system_loss_fraction) {
        return Err(format!(
            "system_loss_fraction must be finite in [0, 1), got {}",
            spec.system_loss_fraction
        ));
    }
    Ok((gti_wh_per_m2 / 1000.0) * spec.capacity_kwp * (1.0 - spec.system_loss_fraction))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SunPositionInput, get_sun_position};

    const DEG: f64 = PI / 180.0;

    #[test]
    fn surface_normals_and_grazing_self_shading() {
        let n_horiz = surface_normal_enu(HORIZONTAL_SURFACE).unwrap();
        assert_eq!(
            n_horiz,
            EnuVector {
                e: 0.0,
                n: 0.0,
                u: 1.0
            }
        );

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
        assert!(
            elev_2000 - sea > 100.0,
            "expected substantial altitude gain, got {sea} vs {elev_2000}"
        );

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

    #[test]
    fn hay_davies_gti_horizontal_closure_north_facade_diffuse_and_pvwatts_yield() {
        // 1. Horizontal unobstructed closure: GTI(tilt=0, SVF=1, tau=1) == GHI exactly.
        for alt_deg in [5.0, 20.0, 45.0, 75.0] {
            let gti = global_tilted_irradiance(GlobalTiltedIrradianceInput {
                altitude_rad: alt_deg * DEG,
                azimuth_rad: PI,
                attenuation: 1.0,
                surface: None,
                svf_horizontal: 1.0,
                svf_surface: 1.0,
                albedo: DEFAULT_ALBEDO,
                earth_sun_distance_au: 1.0,
                elevation_metres: 500.0,
                linke_turbidity: 3.0,
            })
            .unwrap();
            assert_eq!(gti.poa_reflected_wm2, 0.0);
            assert!(
                (gti.gti_wm2 - gti.ghi_wm2).abs() < 1e-11,
                "GTI ({}) != GHI ({}) at {alt_deg}°",
                gti.gti_wm2,
                gti.ghi_wm2
            );
        }

        // 2. Self-shaded vertical North facade at due-South 45° sun has 0 direct & 0 circumsolar,
        //    but positive isotropic sky diffuse + ground-reflected irradiance that drops as SVF drops.
        let north_wall = Some(SurfaceOrientation {
            tilt_rad: PI / 2.0,
            azimuth_rad: 0.0,
        });
        let open_north = global_tilted_irradiance(GlobalTiltedIrradianceInput {
            altitude_rad: 45.0 * DEG,
            azimuth_rad: PI,
            attenuation: 0.0,
            surface: north_wall,
            svf_horizontal: 1.0,
            svf_surface: 0.5,
            albedo: 0.20,
            earth_sun_distance_au: 1.0,
            elevation_metres: 0.0,
            linke_turbidity: 3.0,
        })
        .unwrap();
        assert_eq!(open_north.poa_direct_wm2, 0.0);
        assert_eq!(open_north.poa_diffuse_circumsolar_wm2, 0.0);
        assert!(open_north.poa_diffuse_isotropic_wm2 > 15.0);
        assert!(open_north.poa_reflected_wm2 > 5.0);
        assert!(open_north.gti_wm2 > 20.0);

        let canyon_north = global_tilted_irradiance(GlobalTiltedIrradianceInput {
            svf_horizontal: 0.25,
            svf_surface: 0.15,
            ..GlobalTiltedIrradianceInput {
                altitude_rad: 45.0 * DEG,
                azimuth_rad: PI,
                attenuation: 0.0,
                surface: north_wall,
                svf_horizontal: 1.0,
                svf_surface: 0.5,
                albedo: 0.20,
                earth_sun_distance_au: 1.0,
                elevation_metres: 0.0,
                linke_turbidity: 3.0,
            }
        })
        .unwrap();
        assert!(canyon_north.gti_wm2 < open_north.gti_wm2);

        // 3. PVWatts v5 yield: 1000 Wh/m² on 1 kWp at 14% loss == 0.86 kWh.
        let y_specific = pv_yield_kwh_from_irradiation_wh(1000.0, PvSpec::default()).unwrap();
        assert!((y_specific - 0.86).abs() < 1e-12);
        let y_5kw = pv_yield_kwh_from_irradiation_wh(
            1000.0,
            PvSpec {
                capacity_kwp: 5.0,
                system_loss_fraction: 0.14,
            },
        )
        .unwrap();
        assert!((y_5kw - 4.30).abs() < 1e-12);
    }
}
