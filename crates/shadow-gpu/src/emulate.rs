//! Deterministic Rust `f32` reference emulator for [`SPATIAL_GRID_WGSL`](crate::wgsl::SPATIAL_GRID_WGSL).

use crate::pack::GpuGridBuffers;
use opensun_data_model::{Failure, OpenSunResult};
use serde::{Deserialize, Serialize};

const EPS_LEN: f32 = 1e-5;
const EPS_DIR: f32 = 1e-6;
const EPS_DET: f32 = 1e-9;
const BARY_EPS: f32 = 1e-5;
const REFRACTION_FACTOR: f32 = 0.87;

/// Per-cell `f32` output decoded from the WebGPU `out_cells` (`array<vec2<f32>>`) storage buffer
/// or returned by [`emulate_wgsl_f32`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuGridRawOutput {
    pub direct_sun_hours: Vec<f32>,
    pub direct_irradiation_wh_per_m2: Vec<f32>,
}

impl GpuGridRawOutput {
    /// Decode flat interleaved `[sun_hours_0, wh_0, sun_hours_1, wh_1, ...]` from WebGPU `out_cells`.
    pub fn from_interleaved_vec2(raw: &[f32], expected_cells: usize) -> OpenSunResult<Self> {
        let Some(expected_len) = expected_cells.checked_mul(2) else {
            return Err(Failure::malformed("expected_cells * 2 overflows usize"));
        };
        if raw.len() != expected_len {
            return Err(Failure::malformed(format!(
                "WebGPU out_cells length mismatch: expected {expected_len} f32s for {expected_cells} cells, got {}",
                raw.len()
            )));
        }
        let mut direct_sun_hours = Vec::with_capacity(expected_cells);
        let mut direct_irradiation_wh_per_m2 = Vec::with_capacity(expected_cells);
        for &[sh, wh] in raw.as_chunks::<2>().0 {
            direct_sun_hours.push(sh);
            direct_irradiation_wh_per_m2.push(wh);
        }
        Ok(Self {
            direct_sun_hours,
            direct_irradiation_wh_per_m2,
        })
    }

    /// Encode into flat interleaved `vec2<f32>` layout matching WebGPU `out_cells`.
    pub fn to_interleaved_vec2(&self) -> Vec<f32> {
        let n = self
            .direct_sun_hours
            .len()
            .min(self.direct_irradiation_wh_per_m2.len());
        let mut out = Vec::with_capacity(n * 2);
        for i in 0..n {
            out.push(self.direct_sun_hours[i]);
            out.push(self.direct_irradiation_wh_per_m2[i]);
        }
        out
    }
}

#[inline]
fn is_non_finite_f32(x: f32) -> bool {
    (x.to_bits() & 0x7fff_ffff) >= 0x7f80_0000
}

#[inline]
fn vec4_f32(slice: &[f32], idx: u32) -> [f32; 4] {
    let base = (idx as usize) * 4;
    if base + 4 <= slice.len() {
        [
            slice[base],
            slice[base + 1],
            slice[base + 2],
            slice[base + 3],
        ]
    } else {
        [0.0; 4]
    }
}

#[inline]
fn vec4_u32(slice: &[u32], idx: u32) -> [u32; 4] {
    let base = (idx as usize) * 4;
    if base + 4 <= slice.len() {
        [
            slice[base],
            slice[base + 1],
            slice[base + 2],
            slice[base + 3],
        ]
    } else {
        [0; 4]
    }
}

#[inline]
fn vec2_f32(slice: &[f32], idx: u32) -> [f32; 2] {
    let base = (idx as usize) * 2;
    if base + 2 <= slice.len() {
        [slice[base], slice[base + 1]]
    } else {
        [0.0; 2]
    }
}

#[inline]
fn dot2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[derive(Debug, Clone, Copy)]
struct DemHorizonConfig {
    cols: u32,
    rows: u32,
    flags: u32,
    e_min: f32,
    n_min: f32,
    step_m: f32,
    march_step_m: f32,
    max_dist_m: f32,
    earth_radius_m: f32,
}

fn is_blocked_by_terrain(
    dem_heights: &[f32],
    obs: [f32; 3],
    ray_dir: [f32; 3],
    dem: DemHorizonConfig,
) -> bool {
    let DemHorizonConfig {
        cols: dem_cols,
        rows: dem_rows,
        flags,
        e_min: dem_e_min,
        n_min: dem_n_min,
        step_m: dem_step_m,
        march_step_m,
        max_dist_m,
        earth_radius_m,
    } = dem;
    if dem_cols < 2
        || dem_rows < 2
        || dem_step_m <= 0.0
        || march_step_m <= 0.0
        || max_dist_m < march_step_m
    {
        return false;
    }
    let horiz_len = (ray_dir[0] * ray_dir[0] + ray_dir[1] * ray_dir[1]).sqrt();
    if horiz_len <= EPS_DIR {
        return false;
    }
    let az_e = ray_dir[0] / horiz_len;
    let az_n = ray_dir[1] / horiz_len;
    let tan_sun_alt = ray_dir[2] / horiz_len;
    let max_x = (dem_cols - 1) as f32;
    let max_y = (dem_rows - 1) as f32;
    let max_steps = ((max_dist_m / march_step_m).floor() as u32) + 1;
    let refract_scale = if (flags & 1) != 0 {
        REFRACTION_FACTOR
    } else {
        1.0
    };

    for step_idx in 1..=max_steps {
        let d = (step_idx as f32) * march_step_m;
        if d > max_dist_m {
            break;
        }
        let se = obs[0] + az_e * d;
        let sn = obs[1] + az_n * d;
        let fx = (se - dem_e_min) / dem_step_m;
        let fy = (sn - dem_n_min) / dem_step_m;
        if fx < 0.0 || fy < 0.0 || fx > max_x || fy > max_y {
            break;
        }

        let x0 = (fx.floor() as u32).min(dem_cols - 1);
        let y0 = (fy.floor() as u32).min(dem_rows - 1);
        let x1 = (x0 + 1).min(dem_cols - 1);
        let y1 = (y0 + 1).min(dem_rows - 1);
        let tx = fx - (x0 as f32);
        let ty = fy - (y0 as f32);

        let w00 = (1.0 - tx) * (1.0 - ty);
        let w10 = tx * (1.0 - ty);
        let w01 = (1.0 - tx) * ty;
        let w11 = tx * ty;

        let idx00 = (y0 * dem_cols + x0) as usize;
        let idx10 = (y0 * dem_cols + x1) as usize;
        let idx01 = (y1 * dem_cols + x0) as usize;
        let idx11 = (y1 * dem_cols + x1) as usize;
        if idx11 >= dem_heights.len() {
            break;
        }
        let h00 = dem_heights[idx00];
        let h10 = dem_heights[idx10];
        let h01 = dem_heights[idx01];
        let h11 = dem_heights[idx11];

        if (w00 > 0.0 && is_non_finite_f32(h00))
            || (w10 > 0.0 && is_non_finite_f32(h10))
            || (w01 > 0.0 && is_non_finite_f32(h01))
            || (w11 > 0.0 && is_non_finite_f32(h11))
        {
            break;
        }

        let mut h_terrain = 0.0_f32;
        if w00 > 0.0 {
            h_terrain += w00 * h00;
        }
        if w10 > 0.0 {
            h_terrain += w10 * h10;
        }
        if w01 > 0.0 {
            h_terrain += w01 * h01;
        }
        if w11 > 0.0 {
            h_terrain += w11 * h11;
        }

        let curvature = if earth_radius_m > 0.0 {
            refract_scale * (d * d) / (2.0 * earth_radius_m)
        } else {
            0.0
        };
        if (h_terrain - curvature - obs[2]) >= tan_sun_alt * d {
            return true;
        }
    }

    false
}

fn point_on_segment(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> bool {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = dot2(d, d);
    let rel = [p[0] - a[0], p[1] - a[1]];
    if len2 < EPS_LEN * EPS_LEN {
        return dot2(rel, rel) < EPS_LEN * EPS_LEN;
    }
    let cross_val = d[0] * rel[1] - d[1] * rel[0];
    if cross_val * cross_val > EPS_LEN * EPS_LEN * len2 {
        return false;
    }
    let proj = dot2(rel, d);
    let slack = EPS_LEN * len2.sqrt();
    proj >= -slack && proj <= len2 + slack
}

fn locate_point_in_ring(verts_f32: &[f32], vert_start: u32, vert_count: u32, p: [f32; 2]) -> u32 {
    if vert_count == 0 {
        return 0;
    }
    let mut inside = false;
    let mut j = vert_count - 1;
    for i in 0..vert_count {
        let a = vec2_f32(verts_f32, vert_start + j);
        let b = vec2_f32(verts_f32, vert_start + i);
        if point_on_segment(a, b, p) {
            return 2;
        }
        if (b[1] > p[1]) != (a[1] > p[1]) {
            let e_at = ((a[0] - b[0]) * (p[1] - b[1])) / (a[1] - b[1]) + b[0];
            if p[0] < e_at {
                inside = !inside;
            }
        }
        j = i;
    }
    if inside { 1 } else { 0 }
}

fn point_in_prism_footprint(
    rings_u32: &[u32],
    verts_f32: &[f32],
    ring_start: u32,
    ring_count: u32,
    p: [f32; 2],
) -> bool {
    if ring_count == 0 {
        return false;
    }
    let outer_ring = vec4_u32(rings_u32, ring_start);
    let outer_loc = locate_point_in_ring(verts_f32, outer_ring[0], outer_ring[1], p);
    if outer_loc == 2 {
        return true;
    }
    if outer_loc == 0 {
        return false;
    }
    for r in 1..ring_count {
        let hole_ring = vec4_u32(rings_u32, ring_start + r);
        let hole_loc = locate_point_in_ring(verts_f32, hole_ring[0], hole_ring[1], p);
        if hole_loc == 2 {
            return true;
        }
        if hole_loc == 1 {
            return false;
        }
    }
    true
}

fn ray_vs_segment_2d_t(origin: [f32; 2], dir: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let seg = [b[0] - a[0], b[1] - a[1]];
    let den = seg[0] * (-dir[1]) + seg[1] * dir[0];
    if den.abs() < EPS_LEN {
        return -1.0;
    }
    let rel = [origin[0] - a[0], origin[1] - a[1]];
    let t = (seg[0] * rel[1] - seg[1] * rel[0]) / den;
    let s = (rel[0] * (-dir[1]) + rel[1] * dir[0]) / den;
    if t < -EPS_LEN {
        return -1.0;
    }
    if s < -EPS_LEN || s > 1.0 + EPS_LEN {
        return -1.0;
    }
    t.max(0.0)
}

#[derive(Debug, Clone, Copy)]
struct PrismSlice {
    ring_start: u32,
    ring_count: u32,
    base_u: f32,
    roof_u: f32,
}

fn ray_vs_prism_hit(
    rings_u32: &[u32],
    verts_f32: &[f32],
    origin: [f32; 3],
    dir: [f32; 3],
    prism: PrismSlice,
) -> bool {
    let PrismSlice {
        ring_start,
        ring_count,
        base_u,
        roof_u,
    } = prism;
    if (dir[2] >= 0.0 && origin[2] > roof_u + EPS_LEN)
        || (dir[2] <= 0.0 && origin[2] < base_u - EPS_LEN)
    {
        return false;
    }
    let o2 = [origin[0], origin[1]];
    let d2 = [dir[0], dir[1]];

    for r in 0..ring_count {
        let ring = vec4_u32(rings_u32, ring_start + r);
        let vert_start = ring[0];
        let vert_count = ring[1];
        if vert_count < 2 {
            continue;
        }
        let mut j = vert_count - 1;
        for i in 0..vert_count {
            let a = vec2_f32(verts_f32, vert_start + j);
            let b = vec2_f32(verts_f32, vert_start + i);
            let t = ray_vs_segment_2d_t(o2, d2, a, b);
            if t >= 0.0 {
                let u_hit = origin[2] + t * dir[2];
                if u_hit >= base_u - EPS_LEN && u_hit <= roof_u + EPS_LEN {
                    return true;
                }
            }
            j = i;
        }
    }

    if dir[2].abs() >= EPS_DIR {
        let on_roof = (origin[2] - roof_u).abs() < EPS_LEN;
        let on_base = (origin[2] - base_u).abs() < EPS_LEN;
        if !on_roof || dir[2] < 0.0 {
            let t_roof = (roof_u - origin[2]) / dir[2];
            if t_roof >= -EPS_LEN {
                let p_roof = [o2[0] + t_roof * d2[0], o2[1] + t_roof * d2[1]];
                if point_in_prism_footprint(rings_u32, verts_f32, ring_start, ring_count, p_roof) {
                    return true;
                }
            }
        }
        if !on_base || dir[2] > 0.0 {
            let t_base = (base_u - origin[2]) / dir[2];
            if t_base >= -EPS_LEN {
                let p_base = [o2[0] + t_base * d2[0], o2[1] + t_base * d2[1]];
                if point_in_prism_footprint(rings_u32, verts_f32, ring_start, ring_count, p_base) {
                    return true;
                }
            }
        }
    }

    false
}

fn ray_vs_triangle_hit(
    roof_tris_f32: &[f32],
    origin: [f32; 3],
    dir: [f32; 3],
    tri_idx: u32,
) -> bool {
    let base = tri_idx * 3;
    let va = vec4_f32(roof_tris_f32, base);
    let vb = vec4_f32(roof_tris_f32, base + 1);
    let vc = vec4_f32(roof_tris_f32, base + 2);
    let a = [va[0], va[1], va[2]];
    let b = [vb[0], vb[1], vb[2]];
    let c = [vc[0], vc[1], vc[2]];
    let max_z = a[2].max(b[2].max(c[2]));
    let min_z = a[2].min(b[2].min(c[2]));
    if (dir[2] >= 0.0 && origin[2] > max_z + EPS_LEN)
        || (dir[2] <= 0.0 && origin[2] < min_z - EPS_LEN)
    {
        return false;
    }

    let e1 = sub3(b, a);
    let e2 = sub3(c, a);
    let pvec = cross3(dir, e2);
    let det = dot3(e1, pvec);
    if det.abs() < EPS_DET {
        return false;
    }
    let inv_det = 1.0 / det;
    let tvec = sub3(origin, a);
    let u = dot3(tvec, pvec) * inv_det;
    if u < -BARY_EPS || u > 1.0 + BARY_EPS {
        return false;
    }
    let qvec = cross3(tvec, e1);
    let v = dot3(dir, qvec) * inv_det;
    if v < -BARY_EPS || u + v > 1.0 + BARY_EPS {
        return false;
    }
    let t = dot3(e2, qvec) * inv_det;
    t > EPS_LEN
}

/// Deterministic Rust `f32` reference emulator matching [`SPATIAL_GRID_WGSL`](crate::wgsl::SPATIAL_GRID_WGSL).
pub fn emulate_wgsl_f32(buffers: &GpuGridBuffers) -> GpuGridRawOutput {
    let counts0 = vec4_u32(&buffers.header_u32, 0);
    let counts1 = vec4_u32(&buffers.header_u32, 1);
    let params0 = vec4_f32(&buffers.header_f32, 0);
    let params1 = vec4_f32(&buffers.header_f32, 1);

    let cell_count = counts0[0];
    let ray_count = counts0[1];
    let prism_count = counts0[2];
    let roof_tri_count = counts0[3];
    let dem_cols = counts1[0];
    let dem_rows = counts1[1];
    let flags = counts1[2];

    let dt_hours = params0[0];
    let sunny_threshold = params0[1];
    let dem_e_min = params0[2];
    let dem_n_min = params0[3];
    let dem_step_m = params1[0];
    let terrain_march_step_m = params1[1];
    let terrain_max_dist_m = params1[2];
    let earth_radius_m = params1[3];

    let cells = buffers.cells_binding_f32();
    let rays = buffers.rays_binding_f32();
    let prisms = buffers.prisms_binding_f32();
    let rings = buffers.rings_binding_u32();
    let verts = buffers.verts_binding_f32();
    let roof_tris = buffers.roof_tris_binding_f32();
    let dem_heights = buffers.dem_heights_binding_f32();

    let dem_cfg = DemHorizonConfig {
        cols: dem_cols,
        rows: dem_rows,
        flags,
        e_min: dem_e_min,
        n_min: dem_n_min,
        step_m: dem_step_m,
        march_step_m: terrain_march_step_m,
        max_dist_m: terrain_max_dist_m,
        earth_radius_m,
    };

    let n_cells = cell_count as usize;
    let mut direct_sun_hours = Vec::with_capacity(n_cells);
    let mut direct_irradiation_wh_per_m2 = Vec::with_capacity(n_cells);

    for cell_idx in 0..cell_count {
        let cell = vec4_f32(cells, cell_idx);
        let obs = [cell[0], cell[1], cell[2]];

        let mut sunny_samples: u32 = 0;
        let mut sum_poa_wm2: f32 = 0.0;

        for r_idx in 0..ray_count {
            let ray = vec4_f32(rays, r_idx);
            let ray_dir = [ray[0], ray[1], ray[2]];
            let clear_poa_wm2 = ray[3];

            if is_blocked_by_terrain(dem_heights, obs, ray_dir, dem_cfg) {
                continue;
            }

            let mut blocked_by_building = false;
            for t_idx in 0..roof_tri_count {
                if ray_vs_triangle_hit(roof_tris, obs, ray_dir, t_idx) {
                    blocked_by_building = true;
                    break;
                }
            }
            if blocked_by_building {
                continue;
            }

            let mut attenuation: f32 = 1.0;
            let mut last_veg_obstacle: u32 = u32::MAX;

            for p_idx in 0..prism_count {
                let meta = vec4_u32(rings, p_idx);
                let ring_start = meta[0];
                let ring_count = meta[1];
                let is_building = meta[2];
                let obstacle_idx = meta[3];

                if is_building == 0 && obstacle_idx == last_veg_obstacle {
                    continue;
                }

                let prism_vals = vec4_f32(prisms, p_idx);
                if ray_vs_prism_hit(
                    rings,
                    verts,
                    obs,
                    ray_dir,
                    PrismSlice {
                        ring_start,
                        ring_count,
                        base_u: prism_vals[0],
                        roof_u: prism_vals[1],
                    },
                ) {
                    if is_building != 0 {
                        blocked_by_building = true;
                        break;
                    }
                    last_veg_obstacle = obstacle_idx;
                    attenuation *= prism_vals[2];
                }
            }

            if blocked_by_building {
                continue;
            }

            if attenuation >= sunny_threshold {
                sunny_samples += 1;
            }
            sum_poa_wm2 += attenuation * clear_poa_wm2;
        }

        direct_sun_hours.push((sunny_samples as f32) * dt_hours);
        direct_irradiation_wh_per_m2.push(sum_poa_wm2 * dt_hours);
    }

    GpuGridRawOutput {
        direct_sun_hours,
        direct_irradiation_wh_per_m2,
    }
}
