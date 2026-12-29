//! 3D roof-facet and vertical-facade solar potential orchestration (`analyze_surface_solar`).

use crate::clock::Clock;
use crate::geo::{SolarDay, solar_day_sample_bounds, solar_day_window};
use crate::scene_load::{LoadedScene, SourceInfo};
use opensun_data_model::{Failure, OpenSunResult};
use opensun_shadow_cpu::{
    PreparedScene, SceneSurfaceSolarResult, SurfaceSolarRequest, evaluate_surface_solar,
};
use serde::{Deserialize, Serialize};

const DEFAULT_SURFACE_INTERVAL_MINUTES: f64 = 15.0;

pub struct SurfaceSolarAnalysisRequest<'a> {
    pub loaded: &'a LoadedScene,
    pub prepared: Option<&'a PreparedScene>,
    pub building_id: Option<&'a str>,
    pub timestamp: f64,
    pub interval_minutes: Option<f64>,
    pub linke_turbidity: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceSolarAnalysis {
    pub surface_solar: SceneSurfaceSolarResult,
    pub day: SolarDay,
    pub sources: Vec<SourceInfo>,
    pub elapsed_ms: f64,
}

pub fn analyze_surface_solar(
    r: &SurfaceSolarAnalysisRequest<'_>,
    clock: &dyn Clock,
) -> OpenSunResult<SurfaceSolarAnalysis> {
    let interval_minutes = r
        .interval_minutes
        .unwrap_or(DEFAULT_SURFACE_INTERVAL_MINUTES);
    if !interval_minutes.is_finite() || interval_minutes <= 0.0 {
        return Err(Failure::malformed(format!(
            "intervalMinutes must be finite and > 0, got {interval_minutes}"
        )));
    }
    let day = solar_day_window(r.loaded.scene.origin.lon, r.timestamp);
    let step_ms = interval_minutes * 60_000.0;
    let (sample_start, sample_end) = solar_day_sample_bounds(day, step_ms);

    let t0 = clock.now_ms();
    let surface_solar = evaluate_surface_solar(
        &r.loaded.scene,
        r.prepared,
        &SurfaceSolarRequest {
            building_id: r.building_id.map(str::to_string),
            start: sample_start,
            end: sample_end,
            interval_minutes,
            linke_turbidity: r.linke_turbidity,
        },
        r.loaded.terrain.as_ref(),
    )?;
    let elapsed_ms = (clock.now_ms() - t0).max(0.0);

    Ok(SurfaceSolarAnalysis {
        surface_solar,
        day,
        sources: r.loaded.sources.clone(),
        elapsed_ms,
    })
}
