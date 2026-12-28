//! CityJSON Coordinate Reference System (`metadata.referenceSystem`) parsing and
//! 6th-order Krüger (1912) / Karney (2011) Transverse Mercator UTM reprojection.

use opensun_data_model::{Failure, OpenSunResult};
use serde_json::Value;

const K0: f64 = 0.9996;
const FALSE_EASTING_M: f64 = 500_000.0;
const FALSE_NORTHING_NORTH_M: f64 = 0.0;
const FALSE_NORTHING_SOUTH_M: f64 = 10_000_000.0;

const MIN_UTM_EASTING_M: f64 = 100_000.0;
const MAX_UTM_EASTING_M: f64 = 900_000.0;
const MIN_UTM_NORTHING_M: f64 = 0.0;
const MAX_UTM_NORTHING_M: f64 = 10_000_000.0;

const GRS80_A: f64 = 6_378_137.0;
const GRS80_F: f64 = 1.0 / 298.257_222_101;

const WGS84_A: f64 = 6_378_137.0;
const WGS84_F: f64 = 1.0 / 298.257_223_563;

/// Supported Coordinate Reference Systems for CityJSON `metadata.referenceSystem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrsSpec {
    /// Geographic WGS84 (`EPSG:4326`, `EPSG:4979`, `OGC:CRS84`, or absent/null `referenceSystem`).
    GeographicWgs84,
    /// ETRS89 / UTM zone 28N..=38N (`EPSG:25828..=25838`), GRS80 ellipsoid, Northern Hemisphere.
    Etrs89Utm { epsg: u32, zone: u8 },
    /// WGS 84 / UTM zone 1N..=60N (`EPSG:32601..=32660`) or 1S..=60S (`EPSG:32701..=32760`), WGS84 ellipsoid.
    Wgs84Utm { epsg: u32, zone: u8, north: bool },
}

impl CrsSpec {
    /// Provenance assumption recorded on every reprojected `BuildingCandidate`, or `None` when
    /// the document is already in geographic WGS84.
    pub fn reprojection_assumption(self) -> Option<String> {
        match self {
            Self::GeographicWgs84 => None,
            Self::Etrs89Utm { epsg, zone } => Some(format!(
                "reprojected from EPSG:{epsg} (ETRS89 / UTM zone {zone}N) to WGS84 via 6th-order Krüger Transverse Mercator; ETRS89 treated as coincident with WGS84 ensemble (< 1 m tectonic offset)"
            )),
            Self::Wgs84Utm { epsg, zone, north } => Some(format!(
                "reprojected from EPSG:{epsg} (WGS 84 / UTM zone {zone}{}) to geographic WGS84 via 6th-order Krüger Transverse Mercator",
                if north { "N" } else { "S" }
            )),
        }
    }
}

#[derive(Clone, Copy)]
struct TmSeries {
    e2: f64,
    k0_a: f64,
    alpha: [f64; 6],
    beta: [f64; 6],
}

/// Precompute 6th-order Krüger (1912) / Karney (2011, Eqs. 14, 35, 36) Transverse Mercator
/// series coefficients for an ellipsoid with semi-major axis `a` and flattening `f`.
const fn tm_series(a: f64, f: f64) -> TmSeries {
    let n = f / (2.0 - f);
    let n2 = n * n;
    let n3 = n2 * n;
    let n4 = n2 * n2;
    let n5 = n4 * n;
    let n6 = n3 * n3;

    let e2 = f * (2.0 - f);
    let rectifying_a = (a / (1.0 + n)) * (1.0 + n2 / 4.0 + n4 / 64.0 + n6 / 256.0);

    let alpha = [
        (1.0 / 2.0) * n - (2.0 / 3.0) * n2 + (5.0 / 16.0) * n3 + (41.0 / 180.0) * n4
            - (127.0 / 288.0) * n5
            + (7891.0 / 37800.0) * n6,
        (13.0 / 48.0) * n2 - (3.0 / 5.0) * n3 + (557.0 / 1440.0) * n4 + (281.0 / 630.0) * n5
            - (1983433.0 / 1935360.0) * n6,
        (61.0 / 240.0) * n3 - (103.0 / 140.0) * n4
            + (15061.0 / 26880.0) * n5
            + (167603.0 / 181440.0) * n6,
        (49561.0 / 161280.0) * n4 - (179.0 / 168.0) * n5 + (6601661.0 / 7257600.0) * n6,
        (34729.0 / 80640.0) * n5 - (3418889.0 / 1995840.0) * n6,
        (212378941.0 / 319334400.0) * n6,
    ];

    let beta = [
        (1.0 / 2.0) * n - (2.0 / 3.0) * n2 + (37.0 / 96.0) * n3
            - (1.0 / 360.0) * n4
            - (81.0 / 512.0) * n5
            + (96199.0 / 604800.0) * n6,
        (1.0 / 48.0) * n2 + (1.0 / 15.0) * n3 - (437.0 / 1440.0) * n4 + (46.0 / 105.0) * n5
            - (1118711.0 / 3870720.0) * n6,
        (17.0 / 480.0) * n3 - (37.0 / 840.0) * n4 - (209.0 / 4480.0) * n5 + (5569.0 / 90720.0) * n6,
        (4397.0 / 161280.0) * n4 - (11.0 / 504.0) * n5 - (830251.0 / 7257600.0) * n6,
        (4583.0 / 161280.0) * n5 - (108847.0 / 3991680.0) * n6,
        (20648693.0 / 638668800.0) * n6,
    ];

    TmSeries {
        e2,
        k0_a: K0 * rectifying_a,
        alpha,
        beta,
    }
}

const GRS80_SERIES: TmSeries = tm_series(GRS80_A, GRS80_F);
const WGS84_SERIES: TmSeries = tm_series(WGS84_A, WGS84_F);

fn unsupported_crs_failure(label: &str, raw: &str) -> Failure {
    let target = if label.eq_ignore_ascii_case(raw) {
        label.to_string()
    } else {
        format!("{label} ({raw})")
    };
    Failure::unsupported(format!(
        "CityJSON referenceSystem {target} is not supported; supported systems are geographic WGS84 (EPSG:4326/4979, OGC:CRS84), ETRS89 / UTM (EPSG:25828..=25838), and WGS 84 / UTM (EPSG:32601..=32660, EPSG:32701..=32760)"
    ))
}

/// Extract `(authority, code)` from OGC CRS HTTP/HTTPS URIs, OGC CRS URNs, or `AUTHORITY:CODE` tokens.
fn extract_authority_code(trimmed: &str) -> Option<(&str, &str)> {
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        let after_scheme = if lower.starts_with("https://") {
            &trimmed[8..]
        } else {
            &trimmed[7..]
        };
        let after_scheme = after_scheme.strip_suffix('/').unwrap_or(after_scheme);
        let lower_host = after_scheme.to_ascii_lowercase();
        let rest = if lower_host.starts_with("www.opengis.net/def/crs/") {
            &after_scheme[24..]
        } else if lower_host.starts_with("opengis.net/def/crs/") {
            &after_scheme[20..]
        } else {
            return None;
        };
        let mut parts = rest.split('/');
        let auth = parts.next()?;
        let ver = parts.next()?;
        let code = parts.next()?;
        if parts.next().is_some() || auth.is_empty() || ver.is_empty() || code.is_empty() {
            return None;
        }
        return Some((auth, code));
    }

    if lower.starts_with("urn:ogc:def:crs:") {
        let rest = &trimmed[16..];
        if rest.contains('/') || rest.contains(',') {
            return None;
        }
        let mut parts = rest.split(':');
        let auth = parts.next()?;
        let _ver = parts.next()?;
        let code = parts.next()?;
        if parts.next().is_some() || auth.is_empty() || code.is_empty() {
            return None;
        }
        return Some((auth, code));
    }

    if !trimmed.contains('/') {
        let mut parts = trimmed.split(':');
        let auth = parts.next()?;
        let code = parts.next()?;
        if parts.next().is_some() || auth.is_empty() || code.is_empty() {
            return None;
        }
        return Some((auth, code));
    }

    None
}

/// Parse CityJSON `metadata.referenceSystem` into a [`CrsSpec`].
///
/// - Absent or `null` defaults to [`CrsSpec::GeographicWgs84`].
/// - Non-string or blank values fail with `Failure::MalformedInput`.
/// - Unsupported CRS definitions fail with `Failure::UnsupportedCapability`.
pub fn parse_reference_system(reference_system: Option<&Value>) -> OpenSunResult<CrsSpec> {
    let Some(val) = reference_system.filter(|v| !v.is_null()) else {
        return Ok(CrsSpec::GeographicWgs84);
    };
    let Some(raw) = val.as_str() else {
        return Err(Failure::malformed(
            "metadata.referenceSystem must be a string URI/URN",
        ));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Failure::malformed("metadata.referenceSystem is blank"));
    }

    let Some((auth, code)) = extract_authority_code(trimmed) else {
        return Err(unsupported_crs_failure(trimmed, trimmed));
    };

    if auth.eq_ignore_ascii_case("OGC") {
        if code.eq_ignore_ascii_case("CRS84") {
            return Ok(CrsSpec::GeographicWgs84);
        }
        return Err(unsupported_crs_failure(&format!("OGC:{code}"), trimmed));
    }

    if auth.eq_ignore_ascii_case("EPSG") {
        let Ok(epsg) = code.parse::<u32>() else {
            return Err(unsupported_crs_failure(&format!("EPSG:{code}"), trimmed));
        };
        return match epsg {
            4326 | 4979 => Ok(CrsSpec::GeographicWgs84),
            25828..=25838 => Ok(CrsSpec::Etrs89Utm {
                epsg,
                zone: (epsg - 25800) as u8,
            }),
            32601..=32660 => Ok(CrsSpec::Wgs84Utm {
                epsg,
                zone: (epsg - 32600) as u8,
                north: true,
            }),
            32701..=32760 => Ok(CrsSpec::Wgs84Utm {
                epsg,
                zone: (epsg - 32700) as u8,
                north: false,
            }),
            _ => Err(unsupported_crs_failure(&format!("EPSG:{epsg}"), trimmed)),
        };
    }

    Err(unsupported_crs_failure(&format!("{auth}:{code}"), trimmed))
}

fn utm_projection_params(crs: CrsSpec) -> OpenSunResult<(TmSeries, u8, f64)> {
    match crs {
        CrsSpec::GeographicWgs84 => Err(Failure::malformed(
            "GeographicWgs84 is already geographic lon/lat and has no UTM zone parameters",
        )),
        CrsSpec::Etrs89Utm { zone, .. } => {
            if !(1..=60).contains(&zone) {
                return Err(Failure::malformed(format!(
                    "UTM zone {zone} is out of valid range 1..=60"
                )));
            }
            Ok((GRS80_SERIES, zone, FALSE_NORTHING_NORTH_M))
        }
        CrsSpec::Wgs84Utm { zone, north, .. } => {
            if !(1..=60).contains(&zone) {
                return Err(Failure::malformed(format!(
                    "UTM zone {zone} is out of valid range 1..=60"
                )));
            }
            let false_northing = if north {
                FALSE_NORTHING_NORTH_M
            } else {
                FALSE_NORTHING_SOUTH_M
            };
            Ok((WGS84_SERIES, zone, false_northing))
        }
    }
}

#[inline]
fn conformal_tan(tau: f64, e: f64) -> f64 {
    let sin_phi = tau / 1.0_f64.hypot(tau);
    let sigma = (e * (e * sin_phi).atanh()).sinh();
    tau * 1.0_f64.hypot(sigma) - sigma * 1.0_f64.hypot(tau)
}

fn forward_tm(
    lon_deg: f64,
    lat_deg: f64,
    series: &TmSeries,
    zone: u8,
    false_northing: f64,
) -> (f64, f64) {
    let lon0_deg = f64::from(zone) * 6.0 - 183.0;
    let mut dlon_deg = lon_deg - lon0_deg;
    if dlon_deg > 180.0 {
        dlon_deg -= 360.0;
    } else if dlon_deg < -180.0 {
        dlon_deg += 360.0;
    }

    let phi = lat_deg.to_radians();
    let dlon = dlon_deg.to_radians();

    let e = series.e2.sqrt();
    let tau = phi.tan();
    let tau_prime = conformal_tan(tau, e);

    let (sin_dlon, cos_dlon) = dlon.sin_cos();
    let xi_prime = tau_prime.atan2(cos_dlon);
    let eta_prime = (sin_dlon / tau_prime.hypot(cos_dlon)).asinh();

    let mut d_xi = 0.0;
    let mut d_eta = 0.0;
    for j in (1..=6).rev() {
        let two_j = 2.0 * (j as f64);
        let a_j = series.alpha[j - 1];
        let (sin_xi, cos_xi) = (two_j * xi_prime).sin_cos();
        let sinh_eta = (two_j * eta_prime).sinh();
        let cosh_eta = (two_j * eta_prime).cosh();
        d_xi += a_j * sin_xi * cosh_eta;
        d_eta += a_j * cos_xi * sinh_eta;
    }

    let xi = xi_prime + d_xi;
    let eta = eta_prime + d_eta;

    let easting = FALSE_EASTING_M + series.k0_a * eta;
    let northing = false_northing + series.k0_a * xi;
    (easting, northing)
}

fn inverse_tm(
    easting: f64,
    northing: f64,
    series: &TmSeries,
    zone: u8,
    false_northing: f64,
) -> (f64, f64) {
    let xi = (northing - false_northing) / series.k0_a;
    let eta = (easting - FALSE_EASTING_M) / series.k0_a;

    let mut d_xi = 0.0;
    let mut d_eta = 0.0;
    for j in (1..=6).rev() {
        let two_j = 2.0 * (j as f64);
        let b_j = series.beta[j - 1];
        let (sin_xi, cos_xi) = (two_j * xi).sin_cos();
        let sinh_eta = (two_j * eta).sinh();
        let cosh_eta = (two_j * eta).cosh();
        d_xi += b_j * sin_xi * cosh_eta;
        d_eta += b_j * cos_xi * sinh_eta;
    }

    let xi_prime = xi - d_xi;
    let eta_prime = eta - d_eta;

    let (sin_xi_p, cos_xi_p) = xi_prime.sin_cos();
    let sinh_eta_p = eta_prime.sinh();

    let tau_prime = sin_xi_p / sinh_eta_p.hypot(cos_xi_p);
    let dlon = sinh_eta_p.atan2(cos_xi_p);

    let e2 = series.e2;
    let e = e2.sqrt();
    let one_minus_e2 = 1.0 - e2;

    let mut tau = tau_prime;
    for _ in 0..8 {
        let tau_i_prime = conformal_tan(tau, e);
        let delta = ((tau_prime - tau_i_prime) / 1.0_f64.hypot(tau_i_prime))
            * ((1.0 + one_minus_e2 * tau * tau) / (one_minus_e2 * 1.0_f64.hypot(tau)));
        tau += delta;
        if delta.abs() <= 1e-16 * (1.0 + tau.abs()) {
            break;
        }
    }

    let lat_deg = tau.atan().to_degrees();
    let lon0_deg = f64::from(zone) * 6.0 - 183.0;
    let mut lon_deg = lon0_deg + dlon.to_degrees();
    if lon_deg > 180.0 {
        lon_deg -= 360.0;
    } else if lon_deg < -180.0 {
        lon_deg += 360.0;
    }
    (lon_deg, lat_deg)
}

/// Forward 6th-order Krüger Transverse Mercator projection: geographic `(lon_deg, lat_deg)` -> UTM `(easting, northing)` in metres.
pub fn lon_lat_to_utm(lon_deg: f64, lat_deg: f64, crs: CrsSpec) -> OpenSunResult<(f64, f64)> {
    let (series, zone, false_northing) = utm_projection_params(crs)?;
    if !lon_deg.is_finite() || !(-180.0..=180.0).contains(&lon_deg) {
        return Err(Failure::malformed(format!(
            "longitude {lon_deg} deg is out of valid range [-180, 180]"
        )));
    }
    if !lat_deg.is_finite() || !(-89.999_999..=89.999_999).contains(&lat_deg) {
        return Err(Failure::malformed(format!(
            "latitude {lat_deg} deg is out of valid Transverse Mercator range (-90, 90)"
        )));
    }
    Ok(forward_tm(lon_deg, lat_deg, &series, zone, false_northing))
}

/// Inverse 6th-order Krüger Transverse Mercator projection: UTM `(easting, northing)` in metres -> geographic `(lon_deg, lat_deg)`.
///
/// Validates `easting` finite in `[100_000.0, 900_000.0]` and `northing` finite in `[0.0, 10_000_000.0]`.
pub fn utm_to_lon_lat(easting: f64, northing: f64, crs: CrsSpec) -> OpenSunResult<(f64, f64)> {
    let (series, zone, false_northing) = utm_projection_params(crs)?;
    if !easting.is_finite() || !(MIN_UTM_EASTING_M..=MAX_UTM_EASTING_M).contains(&easting) {
        return Err(Failure::malformed(format!(
            "UTM easting {easting} m is out of valid range [{MIN_UTM_EASTING_M}, {MAX_UTM_EASTING_M}]"
        )));
    }
    if !northing.is_finite() || !(MIN_UTM_NORTHING_M..=MAX_UTM_NORTHING_M).contains(&northing) {
        return Err(Failure::malformed(format!(
            "UTM northing {northing} m is out of valid range [{MIN_UTM_NORTHING_M}, {MAX_UTM_NORTHING_M}]"
        )));
    }
    let (lon_deg, lat_deg) = inverse_tm(easting, northing, &series, zone, false_northing);
    if !lon_deg.is_finite() || !lat_deg.is_finite() {
        return Err(Failure::malformed(
            "UTM inverse projection produced a non-finite geographic coordinate",
        ));
    }
    Ok((lon_deg, lat_deg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Independent reference Transverse Mercator forward projection using 16-point Gauss-Legendre
    /// quadrature of the exact meridian arc integral M(phi) + Snyder (1987, USGS PP 1395, Eq. 8-9/8-10)
    /// series expansion in `A = dlon * cos(phi)` (completely independent of Krüger n/alpha/beta/chi).
    fn snyder_reference_utm(
        lon_deg: f64,
        lat_deg: f64,
        a: f64,
        f: f64,
        zone: u8,
        north: bool,
    ) -> (f64, f64) {
        let e2 = f * (2.0 - f);
        let ep2 = e2 / (1.0 - e2);
        let phi = lat_deg.to_radians();
        let lon0 = (f64::from(zone) * 6.0 - 183.0).to_radians();
        let dlon = lon_deg.to_radians() - lon0;

        // 8-point Gauss-Legendre nodes/weights on [-1, 1], applied over 16 subintervals for machine-precision M(phi).
        const NODES: [f64; 8] = [
            -0.960_289_856_497_536_3,
            -0.796_666_477_413_626_7,
            -0.525_532_409_916_329,
            -0.183_434_642_495_649_8,
            0.183_434_642_495_649_8,
            0.525_532_409_916_329,
            0.796_666_477_413_626_7,
            0.960_289_856_497_536_3,
        ];
        const WEIGHTS: [f64; 8] = [
            0.101_228_536_290_376_26,
            0.222_381_034_453_374_48,
            0.313_706_645_877_887_27,
            0.362_683_783_378_361_96,
            0.362_683_783_378_361_96,
            0.313_706_645_877_887_27,
            0.222_381_034_453_374_48,
            0.101_228_536_290_376_26,
        ];
        let steps = 16;
        let mut m_arc = 0.0;
        for s in 0..steps {
            let p0 = phi * (s as f64) / (steps as f64);
            let p1 = phi * ((s + 1) as f64) / (steps as f64);
            let mid = 0.5 * (p0 + p1);
            let half = 0.5 * (p1 - p0);
            let mut sub = 0.0;
            for k in 0..8 {
                let p = mid + half * NODES[k];
                let sp = p.sin();
                let rho = a * (1.0 - e2) / (1.0 - e2 * sp * sp).powf(1.5);
                sub += WEIGHTS[k] * rho;
            }
            m_arc += half * sub;
        }

        let sin_p = phi.sin();
        let cos_p = phi.cos();
        let tan_p = phi.tan();
        let n_rad = a / (1.0 - e2 * sin_p * sin_p).sqrt();
        let t = tan_p * tan_p;
        let c = ep2 * cos_p * cos_p;
        let aa = dlon * cos_p;
        let aa2 = aa * aa;
        let aa3 = aa2 * aa;
        let aa4 = aa2 * aa2;
        let aa5 = aa4 * aa;
        let aa6 = aa3 * aa3;

        let easting = FALSE_EASTING_M
            + K0 * n_rad
                * (aa
                    + (1.0 - t + c) * aa3 / 6.0
                    + (5.0 - 18.0 * t + t * t + 72.0 * c - 58.0 * ep2) * aa5 / 120.0);
        let false_n = if north {
            FALSE_NORTHING_NORTH_M
        } else {
            FALSE_NORTHING_SOUTH_M
        };
        let northing = false_n
            + K0 * (m_arc
                + n_rad
                    * tan_p
                    * (aa2 / 2.0
                        + (5.0 - t + 9.0 * c + 4.0 * c * c) * aa4 / 24.0
                        + (61.0 - 58.0 * t + t * t + 600.0 * c - 330.0 * ep2) * aa6 / 720.0));
        (easting, northing)
    }

    #[test]
    fn parse_reference_system_variants_and_rejections() {
        assert_eq!(
            parse_reference_system(None).unwrap(),
            CrsSpec::GeographicWgs84
        );
        assert_eq!(
            parse_reference_system(Some(&Value::Null)).unwrap(),
            CrsSpec::GeographicWgs84
        );

        for wgs in [
            "EPSG:4326",
            "epsg:4979",
            "OGC:CRS84",
            "https://www.opengis.net/def/crs/EPSG/0/4326",
            "https://www.opengis.net/def/crs/EPSG/0/4979",
            "urn:ogc:def:crs:EPSG::4326",
            "urn:ogc:def:crs:EPSG::4979",
            "http://www.opengis.net/def/crs/OGC/1.3/CRS84",
            "urn:ogc:def:crs:OGC:1.3:CRS84",
        ] {
            assert_eq!(
                parse_reference_system(Some(&json!(wgs))).unwrap(),
                CrsSpec::GeographicWgs84,
                "expected GeographicWgs84 for {wgs}"
            );
        }

        for (raw, expected) in [
            (
                "EPSG:25832",
                CrsSpec::Etrs89Utm {
                    epsg: 25832,
                    zone: 32,
                },
            ),
            (
                "https://www.opengis.net/def/crs/EPSG/0/25828",
                CrsSpec::Etrs89Utm {
                    epsg: 25828,
                    zone: 28,
                },
            ),
            (
                "urn:ogc:def:crs:EPSG::25838",
                CrsSpec::Etrs89Utm {
                    epsg: 25838,
                    zone: 38,
                },
            ),
            (
                "EPSG:32601",
                CrsSpec::Wgs84Utm {
                    epsg: 32601,
                    zone: 1,
                    north: true,
                },
            ),
            (
                "https://www.opengis.net/def/crs/EPSG/0/32660",
                CrsSpec::Wgs84Utm {
                    epsg: 32660,
                    zone: 60,
                    north: true,
                },
            ),
            (
                "urn:ogc:def:crs:EPSG::32756",
                CrsSpec::Wgs84Utm {
                    epsg: 32756,
                    zone: 56,
                    north: false,
                },
            ),
            (
                "EPSG:32701",
                CrsSpec::Wgs84Utm {
                    epsg: 32701,
                    zone: 1,
                    north: false,
                },
            ),
        ] {
            assert_eq!(parse_reference_system(Some(&json!(raw))).unwrap(), expected);
        }

        for bad_malformed in [json!(4326), json!(true), json!({}), json!(""), json!("   ")] {
            let err = parse_reference_system(Some(&bad_malformed)).unwrap_err();
            assert_eq!(err.kind_str(), "malformed-input");
        }

        for (unsup, token) in [
            ("EPSG:7415", "EPSG:7415"),
            ("https://www.opengis.net/def/crs/EPSG/0/7415", "EPSG:7415"),
            ("EPSG:27700", "EPSG:27700"),
            ("urn:ogc:def:crs:EPSG::27700", "EPSG:27700"),
            ("EPSG:25827", "EPSG:25827"),
            ("EPSG:25839", "EPSG:25839"),
            ("EPSG:32661", "EPSG:32661"),
            ("EPSG:32761", "EPSG:32761"),
            ("CUSTOM/0/4326", "CUSTOM/0/4326"),
            ("https://example.org/crs/CUSTOM/0/4326", "CUSTOM/0/4326"),
        ] {
            let err = parse_reference_system(Some(&json!(unsup))).unwrap_err();
            assert_eq!(err.kind_str(), "unsupported-capability");
            assert!(
                err.detail().contains(token),
                "detail {:?} missing {token}",
                err.detail()
            );
        }
    }

    #[test]
    fn kruger_round_trip_sub_10nm_across_latitudes_and_hemispheres() {
        for (crs, sign) in [
            (
                CrsSpec::Etrs89Utm {
                    epsg: 25832,
                    zone: 32,
                },
                1.0_f64,
            ),
            (
                CrsSpec::Wgs84Utm {
                    epsg: 32632,
                    zone: 32,
                    north: true,
                },
                1.0_f64,
            ),
            (
                CrsSpec::Wgs84Utm {
                    epsg: 32756,
                    zone: 56,
                    north: false,
                },
                -1.0_f64,
            ),
        ] {
            let zone = match crs {
                CrsSpec::Etrs89Utm { zone, .. } | CrsSpec::Wgs84Utm { zone, .. } => zone,
                CrsSpec::GeographicWgs84 => unreachable!(),
            };
            let lon0 = f64::from(zone) * 6.0 - 183.0;
            for lat_step in 0..=16 {
                let lat = sign * (lat_step as f64) * 5.0; // 0..=80 deg
                for dlon in [-3.0, -2.25, -1.0, -0.1, 0.0, 0.1, 1.0, 2.25, 3.0] {
                    let lon = lon0 + dlon;
                    let (e, n) = lon_lat_to_utm(lon, lat, crs).unwrap();
                    let (lon2, lat2) = utm_to_lon_lat(e, n, crs).unwrap();
                    let (e2, n2) = lon_lat_to_utm(lon2, lat2, crs).unwrap();
                    let err_m = (e2 - e).hypot(n2 - n);
                    assert!(
                        err_m < 1e-5,
                        "round-trip error {err_m:.3e} m >= 1e-5 m at lon={lon}, lat={lat}, crs={crs:?}"
                    );
                }
            }
        }

        // Strongly flattened synthetic ellipsoids (n = 0.02 vs n = 0.01) verify 7th-order O(n^7) convergence
        // of the 6th-order Krüger alpha <-> beta series reversion: halving n reduces residual by ~2^7 = 128x.
        let residual_at_n = |n_val: f64| -> f64 {
            let f_val = 2.0 * n_val / (1.0 + n_val);
            let s = tm_series(6_378_137.0, f_val);
            let (e1, n1) = forward_tm(11.5, 48.0, &s, 32, 0.0);
            let (lo, la) = inverse_tm(e1, n1, &s, 32, 0.0);
            let (e2, n2) = forward_tm(lo, la, &s, 32, 0.0);
            (e2 - e1).hypot(n2 - n1)
        };
        let r_002 = residual_at_n(0.02);
        let r_001 = residual_at_n(0.01);
        let ratio = r_002 / r_001;
        assert!(
            r_001 < 1e-6 && (100.0..=140.0).contains(&ratio),
            "expected O(n^7) reversion scaling (~128x), got r(0.02)={r_002:.3e}, r(0.01)={r_001:.3e}, ratio={ratio:.2}"
        );
    }

    #[test]
    fn geodetic_control_points_munich_berlin_sydney_and_bounds() {
        // Munich Marienplatz (11.5756 E, 48.1372 N) in EPSG:25832 (ETRS89 / UTM zone 32N)
        let munich_crs = CrsSpec::Etrs89Utm {
            epsg: 25832,
            zone: 32,
        };
        let (m_e, m_n) = lon_lat_to_utm(11.5756, 48.1372, munich_crs).unwrap();
        let (m_ref_e, m_ref_n) = snyder_reference_utm(11.5756, 48.1372, GRS80_A, GRS80_F, 32, true);
        assert!(
            (m_e - m_ref_e).hypot(m_n - m_ref_n) < 1e-3,
            "Munich Kruger=({m_e}, {m_n}) vs Snyder=({m_ref_e}, {m_ref_n})"
        );
        assert!((m_e - 691_611.215_5).abs() < 0.01, "Munich easting={m_e}");
        assert!(
            (m_n - 5_334_758.052_7).abs() < 0.01,
            "Munich northing={m_n}"
        );
        let (m_lon, m_lat) = utm_to_lon_lat(m_e, m_n, munich_crs).unwrap();
        assert!((m_lon - 11.5756).abs() < 1e-11);
        assert!((m_lat - 48.1372).abs() < 1e-11);

        // Berlin Brandenburg Gate (13.3777 E, 52.5163 N) in EPSG:25833 (ETRS89 / UTM zone 33N)
        let berlin_crs = CrsSpec::Etrs89Utm {
            epsg: 25833,
            zone: 33,
        };
        let (b_e, b_n) = lon_lat_to_utm(13.3777, 52.5163, berlin_crs).unwrap();
        let (b_ref_e, b_ref_n) = snyder_reference_utm(13.3777, 52.5163, GRS80_A, GRS80_F, 33, true);
        assert!(
            (b_e - b_ref_e).hypot(b_n - b_ref_n) < 1e-3,
            "Berlin Kruger=({b_e}, {b_n}) vs Snyder=({b_ref_e}, {b_ref_n})"
        );
        let (b_lon, b_lat) = utm_to_lon_lat(b_e, b_n, berlin_crs).unwrap();
        assert!((b_lon - 13.3777).abs() < 1e-11);
        assert!((b_lat - 52.5163).abs() < 1e-11);

        // Sydney (151.2093 E, -33.8688 S) in EPSG:32756 (WGS 84 / UTM zone 56S)
        let sydney_crs = CrsSpec::Wgs84Utm {
            epsg: 32756,
            zone: 56,
            north: false,
        };
        let (s_e, s_n) = lon_lat_to_utm(151.2093, -33.8688, sydney_crs).unwrap();
        let (s_ref_e, s_ref_n) =
            snyder_reference_utm(151.2093, -33.8688, WGS84_A, WGS84_F, 56, false);
        assert!(
            (s_e - s_ref_e).hypot(s_n - s_ref_n) < 1e-3,
            "Sydney Kruger=({s_e}, {s_n}) vs Snyder=({s_ref_e}, {s_ref_n})"
        );
        let (s_lon, s_lat) = utm_to_lon_lat(s_e, s_n, sydney_crs).unwrap();
        assert!((s_lon - 151.2093).abs() < 1e-11);
        assert!((s_lat - (-33.8688)).abs() < 1e-11);

        // Out-of-bounds UTM coordinates rejected as malformed-input
        for (bad_e, bad_n) in [
            (0.0, 0.0),
            (99_999.9, 5_000_000.0),
            (900_000.1, 5_000_000.0),
            (500_000.0, -0.1),
            (500_000.0, 10_000_000.1),
            (f64::NAN, 5_000_000.0),
            (500_000.0, f64::INFINITY),
        ] {
            let err = utm_to_lon_lat(bad_e, bad_n, munich_crs).unwrap_err();
            assert_eq!(err.kind_str(), "malformed-input");
        }
    }
}
