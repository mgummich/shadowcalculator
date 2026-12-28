//! 2D spatial solar & irradiation grid orchestration with optional WebGPU acceleration,
//! mandatory CPU-vs-GPU numerical parity verification, and automatic deterministic CPU fallback.

use crate::clock::Clock;
use crate::geo::{AnalysisBBox, solar_day_window};
use crate::scene_load::{LoadedScene, SourceInfo};
use opensun_data_model::OpenSunResult;
use opensun_shadow_cpu::{
    SpatialGridBBox, SpatialGridRequest, SpatialGridResult, spatial_exposure_grid,
};
use opensun_shadow_gpu::{
    ComputeBackend, GpuGridBuffers, GpuGridRawOutput, GpuPackRequest, GpuParityReport,
    SPATIAL_GRID_WGSL, emulate_wgsl_f32, pack_spatial_grid_buffers, validate_gpu_parity,
};
use opensun_solar::{
    DEFAULT_ALBEDO, DEFAULT_LINKE_TURBIDITY, GlobalTiltedIrradianceInput, SunPositionInput,
    SurfaceOrientation, get_sun_position, global_tilted_irradiance,
};
use serde::{Deserialize, Serialize};

const DEFAULT_GRID_DIM: usize = 10;
const DEFAULT_OBSERVER_HEIGHT_M: f64 = 1.6;
const DEFAULT_GRID_INTERVAL_MINUTES: f64 = 15.0;

/// Dependency-inverted WebGPU dispatch seam (mirrors `OverpassTransport` and `DemTileTransport`).
pub trait GpuGridExecutor {
    #[allow(async_fn_in_trait)]
    async fn execute_grid(
        &self,
        wgsl_source: &str,
        buffers: &GpuGridBuffers,
    ) -> Result<GpuGridRawOutput, String>;
}

/// Pure-Rust deterministic `f32` WGSL reference executor for offline CPU-vs-GPU parity verification.
#[derive(Debug, Clone, Copy, Default)]
pub struct EmulatorGpuExecutor;

impl GpuGridExecutor for EmulatorGpuExecutor {
    async fn execute_grid(
        &self,
        _wgsl_source: &str,
        buffers: &GpuGridBuffers,
    ) -> Result<GpuGridRawOutput, String> {
        Ok(emulate_wgsl_f32(buffers))
    }
}

pub struct SpatialGridAnalysisRequest<'a> {
    pub loaded: &'a LoadedScene,
    pub bbox: AnalysisBBox,
    pub cols: Option<usize>,
    pub rows: Option<usize>,
    pub observer_height_metres: Option<f64>,
    pub timestamp: f64,
    pub interval_minutes: Option<f64>,
    pub surface: Option<SurfaceOrientation>,
    pub linke_turbidity: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpatialGridAnalysis {
    pub grid: SpatialGridResult,
    pub backend: ComputeBackend,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_parity: Option<GpuParityReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_fallback_reason: Option<String>,
    pub sources: Vec<SourceInfo>,
    pub cpu_elapsed_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_elapsed_ms: Option<f64>,
}

/// Compute a 2D spatial solar & GTI grid, validating optional WebGPU acceleration against
/// the authoritative CPU reference (`opensun-shadow-cpu`) and falling back cleanly to CPU on
/// any WebGPU unavailability, execution failure, or parity tolerance breach.
pub async fn analyze_spatial_grid<G>(
    r: &SpatialGridAnalysisRequest<'_>,
    gpu_executor: Option<&G>,
    clock: &dyn Clock,
) -> OpenSunResult<SpatialGridAnalysis>
where
    G: GpuGridExecutor + ?Sized,
{
    let cols = r.cols.unwrap_or(DEFAULT_GRID_DIM);
    let rows = r.rows.unwrap_or(DEFAULT_GRID_DIM);
    let height_above_ground = r
        .observer_height_metres
        .unwrap_or(DEFAULT_OBSERVER_HEIGHT_M);
    let interval_minutes = r.interval_minutes.unwrap_or(DEFAULT_GRID_INTERVAL_MINUTES);

    let center_lon = 0.5 * (r.bbox.west + r.bbox.east);
    let day = solar_day_window(center_lon, r.timestamp);
    let step_ms = interval_minutes * 60_000.0;
    let half_ms = 0.5 * step_ms;
    let (sample_start, sample_end) = if step_ms <= day.end - day.start {
        let eps_ms = (half_ms * 1e-6).min(1.0);
        (day.start + half_ms, (day.end - half_ms) + eps_ms)
    } else {
        (day.start, day.end)
    };

    let terrain = r.loaded.terrain.as_ref();
    let cpu_req = SpatialGridRequest {
        bbox: SpatialGridBBox {
            south: r.bbox.south,
            west: r.bbox.west,
            north: r.bbox.north,
            east: r.bbox.east,
        },
        cols,
        rows,
        height_above_ground,
        start: sample_start,
        end: sample_end,
        interval_minutes,
        surface: r.surface,
        linke_turbidity: r.linke_turbidity,
    };

    let tc0 = clock.now_ms();
    let mut cpu_grid = spatial_exposure_grid(&r.loaded.scene, &cpu_req, terrain)?;
    let cpu_elapsed_ms = (clock.now_ms() - tc0).max(0.0);

    let Some(executor) = gpu_executor else {
        return Ok(SpatialGridAnalysis {
            grid: cpu_grid,
            backend: ComputeBackend::Cpu,
            gpu_parity: None,
            gpu_fallback_reason: None,
            sources: r.loaded.sources.clone(),
            cpu_elapsed_ms,
            gpu_elapsed_ms: None,
        });
    };

    let tg0 = clock.now_ms();
    let pack_res = pack_spatial_grid_buffers(&GpuPackRequest {
        scene: &r.loaded.scene,
        terrain: terrain.map(|t| &t.grid),
        terrain_step_metres: terrain.and_then(|t| t.step_metres),
        terrain_max_distance_metres: terrain.and_then(|t| t.max_distance_metres),
        south: r.bbox.south,
        west: r.bbox.west,
        north: r.bbox.north,
        east: r.bbox.east,
        cols,
        rows,
        height_above_ground,
        start_ms: sample_start,
        end_ms: sample_end,
        interval_minutes,
        surface: r.surface,
        linke_turbidity: r.linke_turbidity,
    });

    let buffers = match pack_res {
        Ok(b) => b,
        Err(f) => {
            return Ok(SpatialGridAnalysis {
                grid: cpu_grid,
                backend: ComputeBackend::Cpu,
                gpu_parity: None,
                gpu_fallback_reason: Some(format!(
                    "GPU buffer pack fallback: {}",
                    f.display_text()
                )),
                sources: r.loaded.sources.clone(),
                cpu_elapsed_ms,
                gpu_elapsed_ms: Some((clock.now_ms() - tg0).max(0.0)),
            });
        }
    };

    let gpu_raw = match executor.execute_grid(SPATIAL_GRID_WGSL, &buffers).await {
        Ok(out) => out,
        Err(err_msg) => {
            return Ok(SpatialGridAnalysis {
                grid: cpu_grid,
                backend: ComputeBackend::Cpu,
                gpu_parity: None,
                gpu_fallback_reason: Some(err_msg),
                sources: r.loaded.sources.clone(),
                cpu_elapsed_ms,
                gpu_elapsed_ms: Some((clock.now_ms() - tg0).max(0.0)),
            });
        }
    };
    let gpu_elapsed_ms = (clock.now_ms() - tg0).max(0.0);

    let cpu_sh: Vec<f64> = cpu_grid.cells.iter().map(|c| c.direct_sun_hours).collect();
    let cpu_wh: Vec<f64> = cpu_grid
        .cells
        .iter()
        .map(|c| c.direct_irradiation_wh_per_m2)
        .collect();
    let dt_hours = interval_minutes / 60.0;

    match validate_gpu_parity(&cpu_sh, &cpu_wh, &gpu_raw, cols, dt_hours, None) {
        Ok(report) if report.passed => {
            // Decompose GTI into beam-independent sky/diffuse-reflected ambient vs beam-coupled
            // (direct POA + Hay-Davies circumsolar + direct-beam ground reflection) so edge cells
            // where GPU direct beam differs from CPU scale circumsolar/beam-reflected consistently.
            let center_lat = 0.5 * (r.bbox.south + r.bbox.north);
            let center_elev_m = terrain
                .and_then(|t| {
                    opensun_terrain::sample_elevation(&t.grid, center_lon, center_lat).ok()
                })
                .unwrap_or(0.0_f64)
                .max(0.0_f64);
            let tl = r.linke_turbidity.unwrap_or(DEFAULT_LINKE_TURBIDITY);
            let (iso_wh_coeff, diff_refl_wh_coeff, unshaded_beam_ratio) =
                compute_day_gti_coeffs(DayGtiQuery {
                    lon: center_lon,
                    lat: center_lat,
                    elevation_metres: center_elev_m,
                    sample_start,
                    sample_end,
                    step_ms,
                    dt_hours,
                    surface: r.surface,
                    linke_turbidity: tl,
                });

            let mut min_sh = f64::INFINITY;
            let mut max_sh = f64::NEG_INFINITY;
            let mut sum_sh = 0.0;
            let mut min_gti = f64::INFINITY;
            let mut max_gti = f64::NEG_INFINITY;
            for (i, cell) in cpu_grid.cells.iter_mut().enumerate() {
                let cpu_direct = cell.direct_irradiation_wh_per_m2;
                let cpu_global = cell.global_irradiation_wh_per_m2;
                let ambient_wh = (iso_wh_coeff * cell.svf_surface
                    + diff_refl_wh_coeff * cell.svf_horizontal)
                    .min(cpu_global)
                    .max(0.0);
                let g_sh = f64::from(gpu_raw.direct_sun_hours[i]);
                let g_wh = f64::from(gpu_raw.direct_irradiation_wh_per_m2[i]).max(0.0);

                let new_global = if cpu_direct > 1e-9 {
                    let cpu_beam_coupled = (cpu_global - ambient_wh).max(0.0);
                    ambient_wh + cpu_beam_coupled * (g_wh / cpu_direct)
                } else if g_wh > 0.0 {
                    ambient_wh + g_wh * unshaded_beam_ratio
                } else {
                    cpu_global
                };

                cell.direct_sun_hours = g_sh;
                cell.direct_irradiation_wh_per_m2 = g_wh;
                cell.global_irradiation_wh_per_m2 = new_global;

                min_sh = min_sh.min(g_sh);
                max_sh = max_sh.max(g_sh);
                sum_sh += g_sh;
                min_gti = min_gti.min(new_global);
                max_gti = max_gti.max(new_global);
            }
            if !cpu_grid.cells.is_empty() {
                cpu_grid.min_direct_sun_hours = min_sh;
                cpu_grid.max_direct_sun_hours = max_sh;
                cpu_grid.mean_direct_sun_hours = sum_sh / (cpu_grid.cells.len() as f64);
                cpu_grid.min_global_irradiation_wh_per_m2 = min_gti;
                cpu_grid.max_global_irradiation_wh_per_m2 = max_gti;
            }
            Ok(SpatialGridAnalysis {
                grid: cpu_grid,
                backend: ComputeBackend::WebGpu,
                gpu_parity: Some(report),
                gpu_fallback_reason: None,
                sources: r.loaded.sources.clone(),
                cpu_elapsed_ms,
                gpu_elapsed_ms: Some(gpu_elapsed_ms),
            })
        }
        Ok(report) => Ok(SpatialGridAnalysis {
            grid: cpu_grid,
            backend: ComputeBackend::Cpu,
            gpu_parity: Some(report),
            gpu_fallback_reason: Some(format!(
                "WebGPU output exceeded CPU parity tolerance (max_diff={:.3} h, mean_diff={:.3} h, rel_irrad={:.4}); fell back to deterministic CPU reference",
                report.max_sun_hours_diff,
                report.mean_sun_hours_diff,
                report.mean_irradiation_rel_diff
            )),
            sources: r.loaded.sources.clone(),
            cpu_elapsed_ms,
            gpu_elapsed_ms: Some(gpu_elapsed_ms),
        }),
        Err(f) => Ok(SpatialGridAnalysis {
            grid: cpu_grid,
            backend: ComputeBackend::Cpu,
            gpu_parity: None,
            gpu_fallback_reason: Some(format!(
                "WebGPU parity check failed ({}); fell back to deterministic CPU reference",
                f.display_text()
            )),
            sources: r.loaded.sources.clone(),
            cpu_elapsed_ms,
            gpu_elapsed_ms: Some(gpu_elapsed_ms),
        }),
    }
}

#[derive(Debug, Clone, Copy)]
struct DayGtiQuery {
    lon: f64,
    lat: f64,
    elevation_metres: f64,
    sample_start: f64,
    sample_end: f64,
    step_ms: f64,
    dt_hours: f64,
    surface: Option<SurfaceOrientation>,
    linke_turbidity: f64,
}

fn compute_day_gti_coeffs(q: DayGtiQuery) -> (f64, f64, f64) {
    let mut iso_wh_coeff = 0.0_f64;
    let mut diff_refl_wh_coeff = 0.0_f64;
    let mut unshaded_direct_wh = 0.0_f64;
    let mut unshaded_beam_coupled_wh = 0.0_f64;

    let mut k: usize = 0;
    loop {
        let t = q.sample_start + ((k as f64) * q.step_ms).round();
        if t > q.sample_end {
            break;
        }
        let pos = get_sun_position(SunPositionInput {
            latitude: q.lat,
            longitude: q.lon,
            timestamp: t,
        });
        if pos.altitude > 0.0 {
            if let Ok(shaded_iso) = global_tilted_irradiance(GlobalTiltedIrradianceInput {
                altitude_rad: pos.altitude,
                azimuth_rad: pos.azimuth,
                attenuation: 0.0,
                surface: q.surface,
                svf_horizontal: 0.0,
                svf_surface: 1.0,
                albedo: DEFAULT_ALBEDO,
                earth_sun_distance_au: pos.earth_sun_distance_au,
                elevation_metres: q.elevation_metres,
                linke_turbidity: q.linke_turbidity,
            }) {
                iso_wh_coeff += shaded_iso.poa_diffuse_isotropic_wm2 * q.dt_hours;
            }
            if let Ok(shaded_refl) = global_tilted_irradiance(GlobalTiltedIrradianceInput {
                altitude_rad: pos.altitude,
                azimuth_rad: pos.azimuth,
                attenuation: 0.0,
                surface: q.surface,
                svf_horizontal: 1.0,
                svf_surface: 0.0,
                albedo: DEFAULT_ALBEDO,
                earth_sun_distance_au: pos.earth_sun_distance_au,
                elevation_metres: q.elevation_metres,
                linke_turbidity: q.linke_turbidity,
            }) {
                diff_refl_wh_coeff += shaded_refl.poa_reflected_wm2 * q.dt_hours;
            }
            if let Ok(unshaded) = global_tilted_irradiance(GlobalTiltedIrradianceInput {
                altitude_rad: pos.altitude,
                azimuth_rad: pos.azimuth,
                attenuation: 1.0,
                surface: q.surface,
                svf_horizontal: 0.0,
                svf_surface: 0.0,
                albedo: DEFAULT_ALBEDO,
                earth_sun_distance_au: pos.earth_sun_distance_au,
                elevation_metres: q.elevation_metres,
                linke_turbidity: q.linke_turbidity,
            }) {
                unshaded_direct_wh += unshaded.poa_direct_wm2 * q.dt_hours;
                unshaded_beam_coupled_wh += unshaded.gti_wm2 * q.dt_hours;
            }
        }
        k += 1;
    }

    let ratio = if unshaded_direct_wh > 1e-9 {
        unshaded_beam_coupled_wh / unshaded_direct_wh
    } else {
        1.0
    };
    (iso_wh_coeff, diff_refl_wh_coeff, ratio)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::bbox_around;
    use crate::scene_load::import_provider_json;
    use opensun_data_model::SceneOrigin;
    use std::f64::consts::{FRAC_PI_4, PI};
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    struct ZeroClock;
    impl Clock for ZeroClock {
        fn now_ms(&self) -> f64 {
            0.0
        }
    }

    struct EdgeZeroBeamGpu {
        edge_idx: usize,
    }
    impl GpuGridExecutor for EdgeZeroBeamGpu {
        async fn execute_grid(
            &self,
            _wgsl_source: &str,
            buffers: &GpuGridBuffers,
        ) -> Result<GpuGridRawOutput, String> {
            let mut out = emulate_wgsl_f32(buffers);
            out.direct_sun_hours[self.edge_idx] = 0.0;
            out.direct_irradiation_wh_per_m2[self.edge_idx] = 0.0;
            Ok(out)
        }
    }

    fn block_on_ready<F: Future>(fut: F) -> F::Output {
        let waker = Waker::noop();
        let mut ctx = Context::from_waker(waker);
        let mut pinned = std::pin::pin!(fut);
        match pinned.as_mut().poll(&mut ctx) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("future unexpectedly pending"),
        }
    }

    #[test]
    fn gpu_zero_beam_edge_cell_drops_circumsolar_and_beam_reflected_to_ambient() {
        // Build a 6x5 grid across an E-W wall so an interior N-S step-edge cell has positive CPU beam;
        // when GPU resolves that step-edge cell to 0 Wh/m² direct beam, its tilted GTI must drop cleanly
        // to pure isotropic + diffuse-reflected ambient (no unshaded circumsolar/beam-reflected leak).
        let origin = SceneOrigin {
            lon: 11.5756,
            lat: 48.1372,
        };
        let osm_wall = serde_json::json!({
            "elements": [
                { "type": "node", "id": 1, "lon": 11.5748, "lat": 48.1370 },
                { "type": "node", "id": 2, "lon": 11.5764, "lat": 48.1370 },
                { "type": "node", "id": 3, "lon": 11.5764, "lat": 48.1371 },
                { "type": "node", "id": 4, "lon": 11.5748, "lat": 48.1371 },
                { "type": "way", "id": 1, "nodes": [1, 2, 3, 4, 1], "tags": { "building": "yes", "height": "35" } }
            ]
        })
        .to_string();
        let loaded = import_provider_json(&osm_wall, origin, None, &ZeroClock).unwrap();
        let surface = Some(SurfaceOrientation {
            tilt_rad: FRAC_PI_4,
            azimuth_rad: PI,
        });
        let cols = 10;
        let rows = 10;
        let req = SpatialGridAnalysisRequest {
            loaded: &loaded,
            bbox: bbox_around(origin.lon, origin.lat, 55.0),
            cols: Some(cols),
            rows: Some(rows),
            observer_height_metres: Some(1.5),
            timestamp: 1_774_008_000_000.0, // 2026-03-20T12:00Z
            interval_minutes: Some(15.0),
            surface,
            linke_turbidity: Some(3.0),
        };

        let cpu_res = block_on_ready(analyze_spatial_grid::<EmulatorGpuExecutor>(
            &req, None, &ZeroClock,
        ))
        .unwrap();

        let edge_idx = (0..(cols * rows))
            .filter(|&idx| {
                let here = cpu_res.grid.cells[idx].direct_sun_hours;
                let r = idx / cols;
                let c = idx % cols;
                here > 0.0
                    && ((r > 0
                        && (here - cpu_res.grid.cells[idx - cols].direct_sun_hours).abs() > 0.26)
                        || (r + 1 < rows
                            && (here - cpu_res.grid.cells[idx + cols].direct_sun_hours).abs()
                                > 0.26)
                        || (c > 0
                            && (here - cpu_res.grid.cells[idx - 1].direct_sun_hours).abs() > 0.26)
                        || (c + 1 < cols
                            && (here - cpu_res.grid.cells[idx + 1].direct_sun_hours).abs() > 0.26))
            })
            .min_by(|&a, &b| {
                cpu_res.grid.cells[a]
                    .direct_sun_hours
                    .total_cmp(&cpu_res.grid.cells[b].direct_sun_hours)
            })
            .expect("must have at least one 2D step-edge cell with positive CPU beam");

        let cpu_cell = &cpu_res.grid.cells[edge_idx];
        let cpu_non_direct =
            cpu_cell.global_irradiation_wh_per_m2 - cpu_cell.direct_irradiation_wh_per_m2;

        let gpu_edge_res = block_on_ready(analyze_spatial_grid(
            &req,
            Some(&EdgeZeroBeamGpu { edge_idx }),
            &ZeroClock,
        ))
        .unwrap();
        assert_eq!(
            gpu_edge_res.backend,
            ComputeBackend::WebGpu,
            "fallback_reason={:?}",
            gpu_edge_res.gpu_fallback_reason
        );
        let day = solar_day_window(origin.lon, req.timestamp);
        let step_ms: f64 = 15.0 * 60_000.0;
        let half_ms = 0.5 * step_ms;
        let eps_ms = (half_ms * 1e-6).min(1.0);
        let (iso_c, refl_c, _) = compute_day_gti_coeffs(DayGtiQuery {
            lon: origin.lon,
            lat: origin.lat,
            elevation_metres: 0.0,
            sample_start: day.start + half_ms,
            sample_end: (day.end - half_ms) + eps_ms,
            step_ms,
            dt_hours: 0.25,
            surface,
            linke_turbidity: 3.0,
        });
        let expected_ambient = iso_c * cpu_cell.svf_surface + refl_c * cpu_cell.svf_horizontal;

        let gpu_cell = &gpu_edge_res.grid.cells[edge_idx];
        assert_eq!(gpu_cell.direct_irradiation_wh_per_m2, 0.0);
        assert!(
            (gpu_cell.global_irradiation_wh_per_m2 - expected_ambient).abs() < 1e-9,
            "zero-beam GPU edge cell GTI ({}) must equal exact beam-independent ambient ({expected_ambient})",
            gpu_cell.global_irradiation_wh_per_m2
        );
        assert!(
            gpu_cell.global_irradiation_wh_per_m2 < cpu_non_direct - 1.0,
            "zero-beam GPU edge cell GTI ({}) must drop Hay-Davies circumsolar + beam-reflected below unshaded non-direct ({cpu_non_direct})",
            gpu_cell.global_irradiation_wh_per_m2
        );
    }
}
