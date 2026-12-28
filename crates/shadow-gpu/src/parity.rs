//! CPU-vs-GPU numerical parity validation and compute backend classification.

use crate::emulate::GpuGridRawOutput;
use opensun_data_model::{Failure, OpenSunResult};
use serde::{Deserialize, Serialize};

/// Execution backend that produced a spatial solar grid result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComputeBackend {
    #[serde(alias = "CPU")]
    Cpu,
    #[serde(alias = "web-gpu", alias = "WebGPU")]
    WebGpu,
}

impl ComputeBackend {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::WebGpu => "webgpu",
        }
    }
}

/// Documented numerical tolerances for validating `f32` WebGPU spatial grid output against
/// the authoritative `f64` CPU reference.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuParityTolerance {
    /// Maximum allowed absolute `direct_sun_hours` error on interior cells (`dt_hours + 1e-2`).
    pub max_interior_sun_hours_abs: f64,
    /// Maximum allowed grid-mean absolute `direct_sun_hours` error (`0.10` h).
    pub mean_sun_hours_abs: f64,
    /// Maximum allowed L1-normalized relative `direct_irradiation_wh_per_m2` error (`0.02` = 2%).
    pub mean_irradiation_rel: f64,
}

impl GpuParityTolerance {
    /// Build default parity tolerances parameterized by temporal sample width `dt_hours`.
    pub const fn for_dt_hours(dt_hours: f64) -> Self {
        Self {
            max_interior_sun_hours_abs: dt_hours + 1e-2,
            mean_sun_hours_abs: 0.10,
            mean_irradiation_rel: 0.02,
        }
    }
}

impl Default for GpuParityTolerance {
    fn default() -> Self {
        Self::for_dt_hours(0.25)
    }
}

/// Quantitative comparison summary between CPU `f64` reference arrays and GPU `f32` output.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuParityReport {
    pub passed: bool,
    pub cell_count: usize,
    pub max_sun_hours_diff: f64,
    pub mean_sun_hours_diff: f64,
    pub mean_irradiation_rel_diff: f64,
    pub edge_step_cells: usize,
}

fn local_2d_neighbor_bounds(
    cpu_sun_hours: &[f64],
    cols: usize,
    rows: usize,
    idx: usize,
) -> (f64, f64) {
    let here = cpu_sun_hours[idx];
    let mut lo = here;
    let mut hi = here;
    let row = idx / cols;
    let col = idx % cols;
    if col > 0 {
        let v = cpu_sun_hours[idx - 1];
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if col + 1 < cols {
        let v = cpu_sun_hours[idx + 1];
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if row > 0 {
        let v = cpu_sun_hours[idx - cols];
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if row + 1 < rows {
        let v = cpu_sun_hours[idx + cols];
        lo = lo.min(v);
        hi = hi.max(v);
    }
    (lo, hi)
}

/// Validate `f32` GPU spatial grid output against `f64` CPU reference slices on a `cols`-wide 2D grid.
///
/// Returns `Err(Failure::MalformedInput { .. })` when slice lengths disagree, are empty,
/// are not an exact multiple of `cols` (`cols > 0`), contain `NaN`/`±Inf`, or when
/// `dt_hours`/tolerances are invalid. Returns `Ok(report)` with `report.passed` indicating
/// whether all parity tolerances were satisfied.
pub fn validate_gpu_parity(
    cpu_sun_hours: &[f64],
    cpu_direct_wh: &[f64],
    gpu: &GpuGridRawOutput,
    cols: usize,
    dt_hours: f64,
    tolerance: Option<GpuParityTolerance>,
) -> OpenSunResult<GpuParityReport> {
    if !dt_hours.is_finite() || dt_hours <= 0.0 {
        return Err(Failure::malformed(format!(
            "dt_hours must be finite and > 0, got {dt_hours}"
        )));
    }
    let cell_count = cpu_sun_hours.len();
    if cell_count == 0 {
        return Err(Failure::malformed("cpu_sun_hours must not be empty"));
    }
    if cols == 0 || !cell_count.is_multiple_of(cols) {
        return Err(Failure::malformed(format!(
            "cols ({cols}) must be > 0 and divide cell_count ({cell_count})"
        )));
    }
    let rows = cell_count / cols;
    if cpu_direct_wh.len() != cell_count {
        return Err(Failure::malformed(format!(
            "CPU slice length mismatch: cpu_sun_hours has {cell_count} cells, cpu_direct_wh has {}",
            cpu_direct_wh.len()
        )));
    }
    if gpu.direct_sun_hours.len() != cell_count
        || gpu.direct_irradiation_wh_per_m2.len() != cell_count
    {
        return Err(Failure::malformed(format!(
            "GPU output length mismatch: expected {cell_count} cells, got {} sun-hour and {} irradiation values",
            gpu.direct_sun_hours.len(),
            gpu.direct_irradiation_wh_per_m2.len()
        )));
    }

    let tol = tolerance.unwrap_or_else(|| GpuParityTolerance::for_dt_hours(dt_hours));
    if !tol.max_interior_sun_hours_abs.is_finite()
        || tol.max_interior_sun_hours_abs < 0.0
        || !tol.mean_sun_hours_abs.is_finite()
        || tol.mean_sun_hours_abs < 0.0
        || !tol.mean_irradiation_rel.is_finite()
        || tol.mean_irradiation_rel < 0.0
    {
        return Err(Failure::malformed(
            "GpuParityTolerance thresholds must be finite and >= 0",
        ));
    }

    let mut max_sun_hours_diff = 0.0_f64;
    let mut max_interior_diff = 0.0_f64;
    let mut sum_sun_hours_diff = 0.0_f64;
    let mut sum_wh_diff = 0.0_f64;
    let mut sum_cpu_wh = 0.0_f64;
    let mut edge_step_cells: usize = 0;
    let mut step_discontinuity_outliers: usize = 0;

    let step_edge_threshold = dt_hours + 1e-2;
    let half_dt = 0.5 * dt_hours;

    for i in 0..cell_count {
        let c_sh = cpu_sun_hours[i];
        let c_wh = cpu_direct_wh[i];
        let g_sh = f64::from(gpu.direct_sun_hours[i]);
        let g_wh = f64::from(gpu.direct_irradiation_wh_per_m2[i]);

        if !c_sh.is_finite() || !c_wh.is_finite() {
            return Err(Failure::malformed(format!(
                "CPU reference contains non-finite value at cell {i}"
            )));
        }
        if !g_sh.is_finite() || !g_wh.is_finite() {
            return Err(Failure::malformed(format!(
                "GPU output contains non-finite value at cell {i}"
            )));
        }

        let sh_diff = (c_sh - g_sh).abs();
        let wh_diff = (c_wh - g_wh).abs();

        max_sun_hours_diff = max_sun_hours_diff.max(sh_diff);
        sum_sun_hours_diff += sh_diff;
        sum_wh_diff += wh_diff;
        sum_cpu_wh += c_wh.abs();

        if sh_diff >= half_dt {
            edge_step_cells += 1;
        }
        let (local_lo, local_hi) = local_2d_neighbor_bounds(cpu_sun_hours, cols, rows, i);
        let is_step_edge =
            (c_sh - local_lo) > step_edge_threshold || (local_hi - c_sh) > step_edge_threshold;
        if is_step_edge {
            let overshoot = (local_lo - g_sh).max(g_sh - local_hi).max(0.0);
            if overshoot > tol.max_interior_sun_hours_abs {
                max_interior_diff = max_interior_diff.max(sh_diff);
            } else if sh_diff > tol.max_interior_sun_hours_abs {
                step_discontinuity_outliers += 1;
            }
        } else {
            max_interior_diff = max_interior_diff.max(sh_diff);
        }
    }

    let mean_sun_hours_diff = sum_sun_hours_diff / (cell_count as f64);
    let mean_irradiation_rel_diff = if sum_cpu_wh > 1e-9 {
        sum_wh_diff / sum_cpu_wh
    } else if sum_wh_diff <= 1e-6 {
        0.0
    } else {
        (sum_wh_diff / (cell_count as f64)).max(1.0)
    };

    let passed = max_interior_diff <= tol.max_interior_sun_hours_abs
        && step_discontinuity_outliers.saturating_mul(20) <= cell_count
        && mean_sun_hours_diff <= tol.mean_sun_hours_abs
        && mean_irradiation_rel_diff <= tol.mean_irradiation_rel;

    Ok(GpuParityReport {
        passed,
        cell_count,
        max_sun_hours_diff,
        mean_sun_hours_diff,
        mean_irradiation_rel_diff,
        edge_step_cells,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_edge_detector_recognizes_north_south_wall_and_prevents_row_end_wraparound() {
        // 5 cols x 6 rows (30 cells). An East-West wall separates rows 0..2 (shaded: 1.0 h)
        // from rows 3..5 (sunny: 10.0 h), producing zero intra-row delta and a pure N-S step.
        let cols = 5;
        let rows = 6;
        let mut cpu_sh = vec![0.0_f64; cols * rows];
        let mut cpu_wh = vec![1000.0_f64; cols * rows];
        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                cpu_sh[idx] = if r < 3 { 1.0 } else { 10.0 };
                cpu_wh[idx] = cpu_sh[idx] * 500.0;
            }
        }

        // Single-cell boundary rounding at interior column (row=2, col=2) along the N-S step edge
        // (`diff = 0.50 > dt_hours + 1e-2 = 0.26`, 1 outlier out of 30 <= 5%) must PASS.
        let mut gpu_ns_edge = GpuGridRawOutput {
            direct_sun_hours: cpu_sh.iter().map(|&v| v as f32).collect(),
            direct_irradiation_wh_per_m2: cpu_wh.iter().map(|&v| v as f32).collect(),
        };
        gpu_ns_edge.direct_sun_hours[2 * cols + 2] += 0.50;
        let rep_ns = validate_gpu_parity(&cpu_sh, &cpu_wh, &gpu_ns_edge, cols, 0.25, None).unwrap();
        assert!(
            rep_ns.passed,
            "expected N-S step edge to be recognized: {rep_ns:?}"
        );

        // Opposite-border test: row 0 ends at col=4 with 10.0 h, while row 1 starts at col=0 with 1.0 h
        // AND all neighbors of (row=1, col=0) in 2D ((row=0,col=0), (row=2,col=0), (row=1,col=1)) are ALSO 1.0 h!
        // A 1D slice detector would falsely wrap (row=1,col=0) against (row=0,col=4)=10.0 h as a step edge.
        // True 2D neighbor detection classifies (row=1,col=0) as a smooth interior/border cell and FAILS on a 0.50 h error!
        let mut cpu_no_wrap = vec![1.0_f64; cols * rows];
        for r in 0..rows {
            cpu_no_wrap[r * cols + (cols - 1)] = 10.0;
        }
        let cpu_no_wrap_wh: Vec<f64> = cpu_no_wrap.iter().map(|&v| v * 500.0).collect();
        let mut gpu_wrap_bug = GpuGridRawOutput {
            direct_sun_hours: cpu_no_wrap.iter().map(|&v| v as f32).collect(),
            direct_irradiation_wh_per_m2: cpu_no_wrap_wh.iter().map(|&v| v as f32).collect(),
        };
        gpu_wrap_bug.direct_sun_hours[cols] += 0.50; // (row=1, col=0): 2D neighbors are all 1.0 h!
        let rep_wrap = validate_gpu_parity(
            &cpu_no_wrap,
            &cpu_no_wrap_wh,
            &gpu_wrap_bug,
            cols,
            0.25,
            None,
        )
        .unwrap();
        assert!(
            !rep_wrap.passed,
            "row-start cell must not wrap across opposite geographic border: {rep_wrap:?}"
        );

        // Invalid `cols` values are rejected cleanly.
        assert!(validate_gpu_parity(&cpu_sh, &cpu_wh, &gpu_ns_edge, 0, 0.25, None).is_err());
        assert!(validate_gpu_parity(&cpu_sh, &cpu_wh, &gpu_ns_edge, 7, 0.25, None).is_err());
    }
}
