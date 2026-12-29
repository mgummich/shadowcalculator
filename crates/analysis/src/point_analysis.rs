//! `analyze_point` and `analyze_annual`: point visibility, solar-day exposure, clear-sky POA
//! irradiation, and seasonal/annual solar summary.

use crate::clock::Clock;
use crate::geo::{SolarDay, solar_day_sample_bounds, solar_day_window};
use crate::scene_load::{LoadedScene, SourceInfo};
use opensun_data_model::{Failure, OpenSunResult};
use opensun_shadow_cpu::{
    AnnualExposure, AnnualExposureRequest, AnnualSamplingMode, Exposure, ExposureRequest, Interval,
    Observer, PointVisibility, PreparedScene, annual_exposure_with_climate,
    point_visibility_and_exposure_with_prepared,
};
use opensun_solar::{MonthlyClimateProfile, SurfaceOrientation};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const DEFAULT_OBSERVER_HEIGHT_M: f64 = 1.6;
const DEFAULT_INTERVAL_MINUTES: f64 = 5.0;
const DEFAULT_ANNUAL_INTERVAL_MINUTES: f64 = 15.0;

pub struct PointAnalysisRequest<'a> {
    pub loaded: &'a LoadedScene,
    pub lon: f64,
    pub lat: f64,
    pub observer_height_metres: Option<f64>,
    pub timestamp: f64,
    pub interval_minutes: Option<f64>,
    pub surface: Option<SurfaceOrientation>,
    pub linke_turbidity: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisTimingsMs {
    pub visibility: f64,
    pub exposure: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PointAnalysis {
    pub visibility: PointVisibility,
    pub exposure: Exposure,
    pub observer_height_metres: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfaceOrientation>,
    pub day: SolarDay,
    pub sources: Vec<SourceInfo>,
    pub failures: Vec<Failure>,
    pub timings_ms: AnalysisTimingsMs,
}

fn dedupe_failures(a: &[Failure], b: &[Failure]) -> Vec<Failure> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for f in a.iter().chain(b.iter()) {
        let key = format!("{}:{}", f.kind_str(), f.detail());
        if seen.insert(key) {
            out.push(f.clone());
        }
    }
    out
}

pub fn analyze_point(
    r: &PointAnalysisRequest<'_>,
    clock: &dyn Clock,
) -> OpenSunResult<PointAnalysis> {
    analyze_point_with_prepared(r, None, clock)
}

/// Stateless point visibility and solar-day exposure analysis, optionally reusing an
/// already-prepared [`PreparedScene`] so interactive UI updates skip 3D roof re-triangulation
/// and BVH construction while preserving full Linke turbidity and limitation semantics.
pub fn analyze_point_with_prepared(
    r: &PointAnalysisRequest<'_>,
    prepared: Option<&PreparedScene>,
    clock: &dyn Clock,
) -> OpenSunResult<PointAnalysis> {
    let interval_minutes = r.interval_minutes.unwrap_or(DEFAULT_INTERVAL_MINUTES);
    if !interval_minutes.is_finite() || interval_minutes <= 0.0 {
        return Err(Failure::malformed(format!(
            "intervalMinutes must be a finite value > 0, got {interval_minutes}"
        )));
    }
    if !r.lon.is_finite() || !(-180.0..=180.0).contains(&r.lon) {
        return Err(Failure::malformed(format!("lon out of range: {}", r.lon)));
    }
    if !r.lat.is_finite() || !(-90.0..=90.0).contains(&r.lat) {
        return Err(Failure::malformed(format!("lat out of range: {}", r.lat)));
    }

    let observer_height_metres = r
        .observer_height_metres
        .unwrap_or(DEFAULT_OBSERVER_HEIGHT_M);
    let observer = Observer {
        lon: r.lon,
        lat: r.lat,
        height_above_ground: observer_height_metres,
        surface: r.surface,
        linke_turbidity: r.linke_turbidity,
    };
    let day = solar_day_window(r.lon, r.timestamp);
    let terrain = r.loaded.terrain.as_ref();

    let t0 = clock.now_ms();
    let step_ms = interval_minutes * 60_000.0;
    let (sample_start, sample_end) = solar_day_sample_bounds(day, step_ms);
    let (visibility, exposure) = point_visibility_and_exposure_with_prepared(
        &r.loaded.scene,
        prepared,
        &ExposureRequest {
            observer,
            start: sample_start,
            end: sample_end,
            interval_minutes,
            now: Some(r.timestamp),
        },
        Some(Interval {
            start: day.start,
            end: day.end,
        }),
        terrain,
    )?;
    let exposure_ms = (clock.now_ms() - t0).max(0.0);

    let failures = dedupe_failures(&visibility.limitations, &exposure.limitations);

    Ok(PointAnalysis {
        visibility,
        exposure,
        observer_height_metres,
        surface: r.surface,
        day,
        sources: r.loaded.sources.clone(),
        failures,
        timings_ms: AnalysisTimingsMs {
            visibility: 0.0,
            exposure: exposure_ms,
        },
    })
}

pub struct AnnualAnalysisRequest<'a> {
    pub loaded: &'a LoadedScene,
    pub lon: f64,
    pub lat: f64,
    pub year: i32,
    pub observer_height_metres: Option<f64>,
    pub interval_minutes: Option<f64>,
    pub mode: Option<AnnualSamplingMode>,
    pub surface: Option<SurfaceOrientation>,
    pub linke_turbidity: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnualAnalysis {
    pub annual: AnnualExposure,
    pub observer_height_metres: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfaceOrientation>,
    pub sources: Vec<SourceInfo>,
    pub elapsed_ms: f64,
}

pub fn analyze_annual(
    r: &AnnualAnalysisRequest<'_>,
    clock: &dyn Clock,
) -> OpenSunResult<AnnualAnalysis> {
    analyze_annual_with_prepared(r, None, clock)
}

/// Stateless annual exposure analysis, optionally reusing an already-prepared [`PreparedScene`].
pub fn analyze_annual_with_prepared(
    r: &AnnualAnalysisRequest<'_>,
    prepared: Option<&PreparedScene>,
    clock: &dyn Clock,
) -> OpenSunResult<AnnualAnalysis> {
    analyze_annual_with_climate(r, prepared, None, clock)
}

/// Stateless annual exposure analysis with optional [`PreparedScene`] reuse and optional
/// empirical [`MonthlyClimateProfile`] (EU JRC PVGIS / TMY) weather scaling.
pub fn analyze_annual_with_climate(
    r: &AnnualAnalysisRequest<'_>,
    prepared: Option<&PreparedScene>,
    climate: Option<&MonthlyClimateProfile>,
    clock: &dyn Clock,
) -> OpenSunResult<AnnualAnalysis> {
    if !r.lon.is_finite() || !(-180.0..=180.0).contains(&r.lon) {
        return Err(Failure::malformed(format!("lon out of range: {}", r.lon)));
    }
    if !r.lat.is_finite() || !(-90.0..=90.0).contains(&r.lat) {
        return Err(Failure::malformed(format!("lat out of range: {}", r.lat)));
    }
    let observer_height_metres = r
        .observer_height_metres
        .unwrap_or(DEFAULT_OBSERVER_HEIGHT_M);
    let observer = Observer {
        lon: r.lon,
        lat: r.lat,
        height_above_ground: observer_height_metres,
        surface: r.surface,
        linke_turbidity: r.linke_turbidity,
    };
    let req = AnnualExposureRequest {
        observer,
        year: r.year,
        interval_minutes: r
            .interval_minutes
            .unwrap_or(DEFAULT_ANNUAL_INTERVAL_MINUTES),
        mode: r.mode.unwrap_or(AnnualSamplingMode::MonthlyRepresentative),
    };
    let t0 = clock.now_ms();
    let annual = annual_exposure_with_climate(
        &r.loaded.scene,
        prepared,
        &req,
        climate,
        r.loaded.terrain.as_ref(),
    )?;
    let elapsed_ms = (clock.now_ms() - t0).max(0.0);

    Ok(AnnualAnalysis {
        annual,
        observer_height_metres,
        surface: r.surface,
        sources: r.loaded.sources.clone(),
        elapsed_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ZeroClock;
    use crate::conflate::no_conflation_metrics;
    use crate::scene_load::{SceneTimingsMs, zero_height_quality_counts};
    use opensun_data_model::{Scene, SceneOrigin};
    use opensun_solar::days_from_civil;
    use std::collections::BTreeMap;

    #[test]
    fn analyze_point_polar_day_samples_288_midpoints_for_exact_24h_and_matches_annual() {
        let origin = SceneOrigin {
            lon: 18.96,
            lat: 69.65,
        };
        let loaded = LoadedScene {
            scene: Scene {
                origin,
                buildings: Vec::new(),
                vegetation: Vec::new(),
                terrain: None,
            },
            candidates: Vec::new(),
            terrain: None,
            building_count: 0,
            vegetation_count: 0,
            height_quality: zero_height_quality_counts(),
            sources: Vec::new(),
            terrain_ref: None,
            terrain_quality: None,
            metrics: no_conflation_metrics(),
            conflict_count: 0,
            rejected_by_provider: BTreeMap::new(),
            failures: Vec::new(),
            timings_ms: SceneTimingsMs {
                buildings: 0.0,
                terrain: 0.0,
                total: 0.0,
            },
        };

        let ts_noon = (days_from_civil(2026, 6, 21) as f64) * 86_400_000.0 + 12.0 * 3_600_000.0;
        let pt5 = analyze_point(
            &PointAnalysisRequest {
                loaded: &loaded,
                lon: origin.lon,
                lat: origin.lat,
                observer_height_metres: None,
                timestamp: ts_noon,
                interval_minutes: Some(5.0),
                surface: None,
                linke_turbidity: None,
            },
            &ZeroClock,
        )
        .expect("analyze_point 5m");

        assert_eq!(pt5.exposure.sample_count, 288);
        assert_eq!(pt5.exposure.direct_sun_hours, 24.0);
        assert_eq!(
            pt5.exposure.window,
            Interval {
                start: pt5.day.start,
                end: pt5.day.end
            }
        );
        assert_eq!(
            pt5.exposure.sunny_intervals,
            vec![Interval {
                start: pt5.day.start,
                end: pt5.day.end
            }]
        );

        let pt15 = analyze_point(
            &PointAnalysisRequest {
                loaded: &loaded,
                lon: origin.lon,
                lat: origin.lat,
                observer_height_metres: None,
                timestamp: ts_noon,
                interval_minutes: Some(15.0),
                surface: None,
                linke_turbidity: None,
            },
            &ZeroClock,
        )
        .expect("analyze_point 15m");

        let ann = analyze_annual(
            &AnnualAnalysisRequest {
                loaded: &loaded,
                lon: origin.lon,
                lat: origin.lat,
                year: 2026,
                observer_height_metres: None,
                interval_minutes: Some(15.0),
                mode: Some(AnnualSamplingMode::MonthlyRepresentative),
                surface: None,
                linke_turbidity: None,
            },
            &ZeroClock,
        )
        .expect("analyze_annual 15m");

        let sol = &ann.annual.cardinal_days.summer_solstice;
        assert_eq!(pt15.exposure.direct_sun_hours, sol.direct_sun_hours);
        assert!(
            (pt15.exposure.direct_irradiation_wh_per_m2 - sol.direct_irradiation_wh_per_m2).abs()
                < 1e-9
        );
    }
}
