//! Structured `window.__opensun` diagnostics payload, frame interval statistics,
//! building quality summaries, and UI provenance formatters.

use crate::map_geojson::height_quality_label;
use crate::params::AppState;
use opensun_analysis::{
    AnnualAnalysis, LoadedScene, Occlusion, PointAnalysis, SpatialGridAnalysis, SunAngles,
};
use opensun_data_model::{
    BuildingObstacle, ConflictField, DataQualityLevel, DataSourceRef, HeightMethod, RoofShape,
};
use opensun_solar::{SunPositionInput, try_get_sun_position};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SunPositionDiag {
    pub azimuth_rad: f64,
    pub altitude_rad: f64,
    pub azimuth_deg: f64,
    pub altitude_deg: f64,
}

pub fn to_sun_position_diag(angles: SunAngles) -> SunPositionDiag {
    SunPositionDiag {
        azimuth_rad: angles.azimuth_rad,
        altitude_rad: angles.altitude_rad,
        azimuth_deg: angles.azimuth_rad.to_degrees(),
        altitude_deg: angles.altitude_rad.to_degrees(),
    }
}

pub fn compute_sun_position_diag(timestamp_ms: f64, lat: f64, lon: f64) -> Option<SunPositionDiag> {
    let pos = try_get_sun_position(SunPositionInput {
        latitude: lat,
        longitude: lon,
        timestamp: timestamp_ms,
    })
    .ok()?;
    Some(to_sun_position_diag(SunAngles {
        azimuth_rad: pos.azimuth,
        altitude_rad: pos.altitude,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraDiag {
    pub lat: f64,
    pub lon: f64,
    pub zoom: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapDiag {
    pub loaded: bool,
    pub style_url: Option<String>,
    pub attribution: Option<String>,
    pub rendered_feature_count: Option<usize>,
    pub camera: Option<CameraDiag>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameSample {
    pub duration_ms: f64,
    pub renders: usize,
    pub render_fps: f64,
    pub render_frame_time_ms_mean: f64,
    pub render_frame_time_ms_p95: f64,
    pub idle_raf_cadence_fps: f64,
}

/// Mean and p95 inter-frame gap in milliseconds over observed render event timestamps.
pub fn interval_stats(times: &[f64]) -> (f64, f64) {
    if times.len() < 2 {
        return (0.0, 0.0);
    }
    let mut gaps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(|a, b| a.total_cmp(b));
    let sum: f64 = gaps.iter().sum();
    let mean = sum / (gaps.len() as f64);
    let idx = ((gaps.len() as f64) * 0.95).floor() as usize;
    let p95 = gaps[idx.min(gaps.len() - 1)];
    (mean, p95)
}

pub fn build_frame_sample(
    duration_ms: f64,
    render_times: &[f64],
    idle_raf_cadence_fps: f64,
) -> FrameSample {
    let (mean, p95) = interval_stats(render_times);
    let renders = render_times.len();
    let render_fps = if duration_ms > 0.0 {
        (renders as f64 / duration_ms) * 1000.0
    } else {
        0.0
    };
    FrameSample {
        duration_ms,
        renders,
        render_fps,
        render_frame_time_ms_mean: mean,
        render_frame_time_ms_p95: p95,
        idle_raf_cadence_fps,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildingHeightQualitySummary {
    pub value: f64,
    pub method: Option<HeightMethod>,
    pub level: Option<DataQualityLevel>,
    pub assumptions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildingRoofQualitySummary {
    pub shape: RoofShape,
    pub ridge_height: Option<f64>,
    pub level: DataQualityLevel,
    pub has_3d_mesh: bool,
    pub face_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildingConflictSummary {
    pub field: ConflictField,
    pub reason: String,
    pub selected: String,
    pub alternatives: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildingQualitySummary {
    pub id: String,
    pub provider: String,
    pub merged_from_providers: Vec<String>,
    pub footprint_level: Option<DataQualityLevel>,
    pub height: BuildingHeightQualitySummary,
    pub roof: Option<BuildingRoofQualitySummary>,
    pub conflicts: Vec<BuildingConflictSummary>,
}

pub fn building_quality_summary(b: &BuildingObstacle) -> BuildingQualitySummary {
    let merged_from_providers = match &b.merged_from {
        Some(list) => list.iter().map(|s| s.provider.clone()).collect(),
        None => vec![b.source.provider.clone()],
    };
    let footprint_level = b.quality.as_ref().map(|q| q.footprint.level);
    let height = BuildingHeightQualitySummary {
        value: b.roof_height - b.base_height,
        method: b.height_method,
        level: b.quality.as_ref().map(|q| q.height.level),
        assumptions: b
            .quality
            .as_ref()
            .map(|q| q.height.assumptions.clone())
            .unwrap_or_default(),
    };
    let roof = b.roof.as_ref().map(|r| BuildingRoofQualitySummary {
        shape: r.shape,
        ridge_height: r.ridge_height,
        level: r.quality.level,
        has_3d_mesh: !r.faces_3d.is_empty(),
        face_count: r.faces_3d.len(),
    });
    let conflicts = b
        .conflicts
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|c| BuildingConflictSummary {
            field: c.field,
            reason: c.reason.clone(),
            selected: c.selected.provider.clone(),
            alternatives: c
                .alternatives
                .iter()
                .map(|a| a.source.provider.clone())
                .collect(),
        })
        .collect();

    BuildingQualitySummary {
        id: b.id.clone(),
        provider: b.source.provider.clone(),
        merged_from_providers,
        footprint_level,
        height,
        roof,
        conflicts,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityDiag {
    pub selected_quality: Option<BuildingQualitySummary>,
    pub terrain_model: Option<String>,
    pub terrain_resolution_metres: Option<f64>,
    pub conflict_count: Option<usize>,
    pub overlay_on: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    pub ready: bool,
    pub state: Option<AppState>,
    pub param_errors: Vec<String>,
    pub map: MapDiag,
    pub errors: Vec<String>,
    pub unhandled_rejections: Vec<String>,
    pub frames: Option<FrameSample>,
    pub obstacle_count: Option<usize>,
    pub terrain_status: Option<String>,
    pub provider_failures: Vec<String>,
    pub backend: &'static str,
    pub sun: Option<SunPositionDiag>,
    pub query_timings_ms: BTreeMap<String, f64>,
    pub analysis: Option<PointAnalysis>,
    pub annual_analysis: Option<AnnualAnalysis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spatial_grid: Option<SpatialGridAnalysis>,
    pub quality: QualityDiag,
    pub reasons: BTreeMap<String, String>,
}

pub fn level_text(level: DataQualityLevel) -> &'static str {
    match level {
        DataQualityLevel::Default => "default (fallback \u{2014} not measured)",
        other => other.as_str(),
    }
}

pub fn source_ref_text(s: &DataSourceRef) -> String {
    let mut parts = vec![s.provider.clone()];
    if let Some(ds) = &s.dataset {
        parts.push(ds.clone());
    }
    if let Some(id) = &s.source_id {
        parts.push(format!("#{id}"));
    }
    parts.join(" ")
}

pub fn occlusion_text(occlusion: &Occlusion, loaded_scene: Option<&LoadedScene>) -> String {
    match occlusion {
        Occlusion::Clear => "nothing (clear line to the sun)".to_string(),
        Occlusion::SunBelowHorizon => "sun is below the horizon".to_string(),
        Occlusion::SurfaceSelfShaded { .. } => {
            "surface self-shaded (sun behind oriented plane)".to_string()
        }
        Occlusion::Terrain {
            horizon_altitude_rad,
        } => format!(
            "terrain (horizon altitude {:.1}\u{00b0})",
            horizon_altitude_rad.to_degrees()
        ),
        Occlusion::Building { obstacle_id } => {
            let quality = loaded_scene
                .and_then(|ls| ls.scene.buildings.iter().find(|b| &b.id == obstacle_id))
                .map(|b| {
                    format!(
                        " (height confidence: {})",
                        height_quality_label(b.height_quality)
                    )
                })
                .unwrap_or_default();
            format!("building {obstacle_id}{quality}")
        }
        Occlusion::Vegetation { obstacle_ids } => {
            format!("vegetation {}", obstacle_ids.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify_scenes::verify_scene;

    #[test]
    fn interval_stats_computes_exact_mean_and_p95() {
        assert_eq!(interval_stats(&[]), (0.0, 0.0));
        assert_eq!(interval_stats(&[10.0]), (0.0, 0.0));
        let (mean, p95) = interval_stats(&[0.0, 16.0, 32.0, 48.0, 100.0]);
        assert!((mean - 25.0).abs() < 1e-12);
        assert_eq!(p95, 52.0);
    }

    #[test]
    fn building_quality_summary_matches_e2e_json_contract() {
        let vs = verify_scene("quality").unwrap();
        let conflict_b = vs
            .loaded
            .scene
            .buildings
            .iter()
            .find(|b| b.id == "q-conflict")
            .unwrap();
        let summary = building_quality_summary(conflict_b);
        let json_val = serde_json::to_value(&summary).unwrap();
        assert_eq!(json_val["id"], "q-conflict");
        assert_eq!(json_val["conflicts"][0]["selected"], "osm");
        assert_eq!(json_val["conflicts"][0]["alternatives"][0], "overture");
    }

    #[test]
    fn occlusion_text_formats_all_six_variants() {
        let vs = verify_scene("buildings").unwrap();
        assert_eq!(
            occlusion_text(&Occlusion::Clear, Some(&vs.loaded)),
            "nothing (clear line to the sun)"
        );
        assert_eq!(
            occlusion_text(&Occlusion::SunBelowHorizon, None),
            "sun is below the horizon"
        );
        assert_eq!(
            occlusion_text(
                &Occlusion::SurfaceSelfShaded {
                    cos_incidence: -0.2
                },
                None
            ),
            "surface self-shaded (sun behind oriented plane)"
        );
        assert_eq!(
            occlusion_text(
                &Occlusion::Building {
                    obstacle_id: "b-levels".to_string()
                },
                Some(&vs.loaded)
            ),
            "building b-levels (height confidence: Estimated from storeys)"
        );
    }
}
