//! EU JRC PVGIS `MRcalc` / TMY JSON boundary parser producing a calibrated [`MonthlyClimateProfile`].

use crate::scene_load::MAX_IMPORT_JSON_BYTES;
use opensun_data_model::{Failure, OpenSunResult};
use opensun_solar::{
    DEFAULT_LINKE_TURBIDITY, MonthlyClimateProfile, MonthlyIrradiationObservation,
};
use serde_json::Value;

/// Parse either an EU JRC PVGIS v5.2/v5.3 `MRcalc` JSON document (`outputs.monthly` with
/// `H(h)_m` and `Kd` / `D/G`) or a direct monthly TMY JSON document (`monthly` array of
/// `{ month, ghiKwhPerM2, diffuseFraction }`), averaging multi-year rows per calendar month.
pub fn parse_pvgis_monthly_json(
    raw_json: &str,
    lat: f64,
    lon: f64,
    elevation_metres: f64,
    year: i32,
    linke_turbidity: Option<f64>,
) -> OpenSunResult<MonthlyClimateProfile> {
    if raw_json.len() > MAX_IMPORT_JSON_BYTES {
        return Err(Failure::malformed(
            "climate JSON exceeds 64 MiB maximum size",
        ));
    }
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|e| Failure::malformed(format!("invalid climate JSON: {e}")))?;

    let source = root
        .get("source")
        .and_then(Value::as_str)
        .or_else(|| {
            root.pointer("/inputs/meteo_data/radiation_db")
                .and_then(Value::as_str)
        })
        .unwrap_or("EU JRC PVGIS TMY")
        .to_string();

    let rows = root
        .pointer("/outputs/monthly")
        .and_then(Value::as_array)
        .or_else(|| {
            root.pointer("/outputs/monthly/fixed")
                .and_then(Value::as_array)
        })
        .or_else(|| root.get("monthly").and_then(Value::as_array))
        .ok_or_else(|| {
            Failure::malformed(
                "expected `outputs.monthly` (PVGIS MRcalc) or `monthly` array in climate JSON",
            )
        })?;

    let mut sum_ghi = [0.0_f64; 12];
    let mut sum_kd = [0.0_f64; 12];
    let mut counts = [0_usize; 12];

    for (idx, item) in rows.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return Err(Failure::malformed(format!(
                "climate monthly[{idx}] must be an object"
            )));
        };
        let Some(month_u64) = obj.get("month").and_then(Value::as_u64) else {
            return Err(Failure::malformed(format!(
                "climate monthly[{idx}].month missing or non-integer"
            )));
        };
        if !(1..=12).contains(&month_u64) {
            return Err(Failure::malformed(format!(
                "climate monthly[{idx}].month out of range 1..=12: {month_u64}"
            )));
        }
        let ghi = obj
            .get("H(h)_m")
            .or_else(|| obj.get("H(i)_m"))
            .or_else(|| obj.get("ghiKwhPerM2"))
            .and_then(Value::as_f64)
            .ok_or_else(|| {
                Failure::malformed(format!(
                    "climate monthly[{idx}] missing `H(h)_m` or `ghiKwhPerM2`"
                ))
            })?;
        let kd = obj
            .get("Kd")
            .or_else(|| obj.get("D2G"))
            .or_else(|| obj.get("diffuseFraction"))
            .and_then(Value::as_f64)
            .unwrap_or(0.48);
        if !ghi.is_finite() || ghi < 0.0 || !kd.is_finite() || !(0.0..=1.0).contains(&kd) {
            return Err(Failure::malformed(format!(
                "climate monthly[{idx}] invalid ghi ({ghi}) or diffuse fraction ({kd})"
            )));
        }
        let m_idx = (month_u64 - 1) as usize;
        sum_ghi[m_idx] += ghi;
        sum_kd[m_idx] += kd;
        counts[m_idx] += 1;
    }

    let mut observations = Vec::with_capacity(12);
    for m_idx in 0..12 {
        if counts[m_idx] == 0 {
            return Err(Failure::malformed(format!(
                "climate JSON missing data for month {}",
                m_idx + 1
            )));
        }
        let inv = 1.0 / (counts[m_idx] as f64);
        observations.push(MonthlyIrradiationObservation {
            month: (m_idx + 1) as u8,
            global_horizontal_kwh_per_m2: sum_ghi[m_idx] * inv,
            diffuse_fraction: (sum_kd[m_idx] * inv).clamp(0.0, 1.0),
        });
    }

    let tl = linke_turbidity.unwrap_or(DEFAULT_LINKE_TURBIDITY);
    MonthlyClimateProfile::from_monthly_horizontal(
        source,
        &observations,
        lat,
        lon,
        elevation_metres,
        year,
        tl,
    )
    .map_err(Failure::malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pvgis_mrcalc_multi_year_json_and_calibrates_factors() {
        let pvgis_json = serde_json::json!({
            "inputs": { "meteo_data": { "radiation_db": "PVGIS-SARAH3" } },
            "outputs": {
                "monthly": [
                    { "year": 2022, "month": 1, "H(h)_m": 26.0, "Kd": 0.64 },
                    { "year": 2023, "month": 1, "H(h)_m": 30.0, "Kd": 0.60 },
                    { "year": 2023, "month": 2, "H(h)_m": 48.0, "Kd": 0.56 },
                    { "year": 2023, "month": 3, "H(h)_m": 92.0, "Kd": 0.50 },
                    { "year": 2023, "month": 4, "H(h)_m": 132.0, "Kd": 0.46 },
                    { "year": 2023, "month": 5, "H(h)_m": 162.0, "Kd": 0.45 },
                    { "year": 2023, "month": 6, "H(h)_m": 174.0, "Kd": 0.44 },
                    { "year": 2023, "month": 7, "H(h)_m": 176.0, "Kd": 0.43 },
                    { "year": 2023, "month": 8, "H(h)_m": 152.0, "Kd": 0.44 },
                    { "year": 2023, "month": 9, "H(h)_m": 108.0, "Kd": 0.47 },
                    { "year": 2023, "month": 10, "H(h)_m": 65.0, "Kd": 0.54 },
                    { "year": 2023, "month": 11, "H(h)_m": 34.0, "Kd": 0.63 },
                    { "year": 2023, "month": 12, "H(h)_m": 23.0, "Kd": 0.66 }
                ]
            }
        })
        .to_string();

        let profile =
            parse_pvgis_monthly_json(&pvgis_json, 48.1372, 11.5756, 515.0, 2026, None).unwrap();
        assert_eq!(profile.source, "PVGIS-SARAH3");
        assert!(profile.beam_scale[5] > 0.3 && profile.beam_scale[5] < 0.85);
    }
}
