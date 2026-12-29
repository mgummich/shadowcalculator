//! Pure W3C WebGPU compute shader (`SPATIAL_GRID_WGSL`) and `@group(0)` binding layout metadata.

use serde::{Deserialize, Serialize};

/// Compute shader 1D workgroup size (`@workgroup_size(64)`).
pub const WORKGROUP_SIZE: u32 = 64;

/// Total number of `@group(0)` bindings (`@binding(0)` through `@binding(9)`).
pub const BINDING_COUNT: u32 = 10;

/// Highest `@binding(N)` index declared in [`SPATIAL_GRID_WGSL`].
pub const MAX_BINDING_INDEX: u32 = BINDING_COUNT - 1;

/// WebGPU buffer binding category in `@group(0)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GpuBindingKind {
    Uniform,
    StorageRead,
    StorageReadWrite,
}

/// Static metadata for one `@group(0)` binding in [`SPATIAL_GRID_WGSL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuBindingDescriptor {
    pub binding: u32,
    pub name: &'static str,
    pub kind: GpuBindingKind,
    pub min_byte_size: u32,
}

/// Authoritative `@group(0)` binding table: 2 uniform buffers + 8 storage buffers
/// (within W3C WebGPU default `maxUniformBuffersPerShaderStage = 12` and
/// `maxStorageBuffersPerShaderStage = 8`).
pub const SPATIAL_GRID_BINDINGS: [GpuBindingDescriptor; 10] = [
    GpuBindingDescriptor {
        binding: 0,
        name: "header_u32",
        kind: GpuBindingKind::Uniform,
        min_byte_size: 32,
    },
    GpuBindingDescriptor {
        binding: 1,
        name: "header_f32",
        kind: GpuBindingKind::Uniform,
        min_byte_size: 32,
    },
    GpuBindingDescriptor {
        binding: 2,
        name: "cells",
        kind: GpuBindingKind::StorageRead,
        min_byte_size: 16,
    },
    GpuBindingDescriptor {
        binding: 3,
        name: "rays",
        kind: GpuBindingKind::StorageRead,
        min_byte_size: 16,
    },
    GpuBindingDescriptor {
        binding: 4,
        name: "prisms",
        kind: GpuBindingKind::StorageRead,
        min_byte_size: 16,
    },
    GpuBindingDescriptor {
        binding: 5,
        name: "rings",
        kind: GpuBindingKind::StorageRead,
        min_byte_size: 16,
    },
    GpuBindingDescriptor {
        binding: 6,
        name: "verts",
        kind: GpuBindingKind::StorageRead,
        min_byte_size: 8,
    },
    GpuBindingDescriptor {
        binding: 7,
        name: "roof_tris",
        kind: GpuBindingKind::StorageRead,
        min_byte_size: 48,
    },
    GpuBindingDescriptor {
        binding: 8,
        name: "dem_heights",
        kind: GpuBindingKind::StorageRead,
        min_byte_size: 4,
    },
    GpuBindingDescriptor {
        binding: 9,
        name: "out_cells",
        kind: GpuBindingKind::StorageReadWrite,
        min_byte_size: 8,
    },
];

/// Compute the 1D workgroup dispatch count `ceil(cell_count / 64)` for [`SPATIAL_GRID_WGSL`].
pub const fn workgroup_count_1d(cell_count: u32) -> u32 {
    cell_count.div_ceil(WORKGROUP_SIZE)
}

/// Complete W3C WebGPU compute shader evaluating direct sun hours and clear-sky direct POA
/// irradiation (`Wh/m²`) across a 2D spatial grid with resampled ENU terrain horizon marching,
/// 3D LoD2 roof + gable-curtain Möller–Trumbore intersection, vertical prisms with courtyard
/// holes, and deduplicated MultiPolygon canopy transmission.
pub const SPATIAL_GRID_WGSL: &str = r#"
const EPS_LEN: f32 = 1e-5;
const EPS_DIR: f32 = 1e-6;
const EPS_DET: f32 = 1e-9;
const BARY_EPS: f32 = 1e-5;
const REFRACTION_FACTOR: f32 = 0.87;

struct HeaderU32 {
    counts0: vec4<u32>,
    counts1: vec4<u32>,
};

struct HeaderF32 {
    params0: vec4<f32>,
    params1: vec4<f32>,
};

struct CellsBuffer {
    data: array<vec4<f32>>,
};

struct RaysBuffer {
    data: array<vec4<f32>>,
};

struct PrismsBuffer {
    data: array<vec4<f32>>,
};

struct RingsBuffer {
    data: array<vec4<u32>>,
};

struct VertsBuffer {
    data: array<vec2<f32>>,
};

struct RoofTrisBuffer {
    data: array<vec4<f32>>,
};

struct DemHeightsBuffer {
    data: array<f32>,
};

struct OutCellsBuffer {
    data: array<vec2<f32>>,
};

@group(0) @binding(0) var<uniform> header_u32: HeaderU32;
@group(0) @binding(1) var<uniform> header_f32: HeaderF32;
@group(0) @binding(2) var<storage, read> cells: CellsBuffer;
@group(0) @binding(3) var<storage, read> rays: RaysBuffer;
@group(0) @binding(4) var<storage, read> prisms: PrismsBuffer;
@group(0) @binding(5) var<storage, read> rings: RingsBuffer;
@group(0) @binding(6) var<storage, read> verts: VertsBuffer;
@group(0) @binding(7) var<storage, read> roof_tris: RoofTrisBuffer;
@group(0) @binding(8) var<storage, read> dem_heights: DemHeightsBuffer;
@group(0) @binding(9) var<storage, read_write> out_cells: OutCellsBuffer;

fn is_non_finite_f32(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) >= 0x7f800000u;
}

fn is_blocked_by_terrain(
    obs: vec3<f32>,
    ray_dir: vec3<f32>,
    dem_cols: u32,
    dem_rows: u32,
    flags: u32,
    dem_e_min: f32,
    dem_n_min: f32,
    dem_step_m: f32,
    march_step_m: f32,
    max_dist_m: f32,
    earth_radius_m: f32
) -> bool {
    if (dem_cols < 2u || dem_rows < 2u || dem_step_m <= 0.0 || march_step_m <= 0.0 || max_dist_m < march_step_m) {
        return false;
    }
    let horiz_len = sqrt(ray_dir.x * ray_dir.x + ray_dir.y * ray_dir.y);
    if (horiz_len <= EPS_DIR) {
        return false;
    }
    let az_e = ray_dir.x / horiz_len;
    let az_n = ray_dir.y / horiz_len;
    let tan_sun_alt = ray_dir.z / horiz_len;
    let max_x = f32(dem_cols - 1u);
    let max_y = f32(dem_rows - 1u);
    let max_steps = u32(floor(max_dist_m / march_step_m)) + 1u;
    var refract_scale: f32 = 1.0;
    if ((flags & 1u) != 0u) {
        refract_scale = REFRACTION_FACTOR;
    }

    for (var step_idx: u32 = 1u; step_idx <= max_steps; step_idx = step_idx + 1u) {
        let d = f32(step_idx) * march_step_m;
        if (d > max_dist_m) {
            break;
        }
        let se = obs.x + az_e * d;
        let sn = obs.y + az_n * d;
        let fx = (se - dem_e_min) / dem_step_m;
        let fy = (sn - dem_n_min) / dem_step_m;
        if (fx < 0.0 || fy < 0.0 || fx > max_x || fy > max_y) {
            break;
        }

        let x0 = min(u32(floor(fx)), dem_cols - 1u);
        let y0 = min(u32(floor(fy)), dem_rows - 1u);
        let x1 = min(x0 + 1u, dem_cols - 1u);
        let y1 = min(y0 + 1u, dem_rows - 1u);
        let tx = fx - f32(x0);
        let ty = fy - f32(y0);

        let w00 = (1.0 - tx) * (1.0 - ty);
        let w10 = tx * (1.0 - ty);
        let w01 = (1.0 - tx) * ty;
        let w11 = tx * ty;

        let h00 = dem_heights.data[y0 * dem_cols + x0];
        let h10 = dem_heights.data[y0 * dem_cols + x1];
        let h01 = dem_heights.data[y1 * dem_cols + x0];
        let h11 = dem_heights.data[y1 * dem_cols + x1];

        if ((w00 > 0.0 && is_non_finite_f32(h00))
            || (w10 > 0.0 && is_non_finite_f32(h10))
            || (w01 > 0.0 && is_non_finite_f32(h01))
            || (w11 > 0.0 && is_non_finite_f32(h11))) {
            break;
        }

        var h_terrain: f32 = 0.0;
        if (w00 > 0.0) {
            h_terrain = h_terrain + w00 * h00;
        }
        if (w10 > 0.0) {
            h_terrain = h_terrain + w10 * h10;
        }
        if (w01 > 0.0) {
            h_terrain = h_terrain + w01 * h01;
        }
        if (w11 > 0.0) {
            h_terrain = h_terrain + w11 * h11;
        }

        var curvature: f32 = 0.0;
        if (earth_radius_m > 0.0) {
            curvature = refract_scale * (d * d) / (2.0 * earth_radius_m);
        }
        if ((h_terrain - curvature - obs.z) >= tan_sun_alt * d) {
            return true;
        }
    }

    return false;
}

fn point_on_segment(a: vec2<f32>, b: vec2<f32>, p: vec2<f32>) -> bool {
    let d = b - a;
    let len2 = dot(d, d);
    let rel = p - a;
    if (len2 < EPS_LEN * EPS_LEN) {
        return dot(rel, rel) < EPS_LEN * EPS_LEN;
    }
    let cross_val = d.x * rel.y - d.y * rel.x;
    if (cross_val * cross_val > EPS_LEN * EPS_LEN * len2) {
        return false;
    }
    let proj = dot(rel, d);
    let slack = EPS_LEN * sqrt(len2);
    return proj >= -slack && proj <= len2 + slack;
}

fn locate_point_in_ring(vert_start: u32, vert_count: u32, p: vec2<f32>) -> u32 {
    if (vert_count == 0u) {
        return 0u;
    }
    var inside: bool = false;
    var j: u32 = vert_count - 1u;
    for (var i: u32 = 0u; i < vert_count; i = i + 1u) {
        let a = verts.data[vert_start + j];
        let b = verts.data[vert_start + i];
        if (point_on_segment(a, b, p)) {
            return 2u;
        }
        if ((b.y > p.y) != (a.y > p.y)) {
            let e_at = ((a.x - b.x) * (p.y - b.y)) / (a.y - b.y) + b.x;
            if (p.x < e_at) {
                inside = !inside;
            }
        }
        j = i;
    }
    if (inside) {
        return 1u;
    }
    return 0u;
}

fn point_in_prism_footprint(ring_start: u32, ring_count: u32, p: vec2<f32>) -> bool {
    if (ring_count == 0u) {
        return false;
    }
    let outer_ring = rings.data[ring_start];
    let outer_loc = locate_point_in_ring(outer_ring.x, outer_ring.y, p);
    if (outer_loc == 2u) {
        return true;
    }
    if (outer_loc == 0u) {
        return false;
    }
    for (var r: u32 = 1u; r < ring_count; r = r + 1u) {
        let hole_ring = rings.data[ring_start + r];
        let hole_loc = locate_point_in_ring(hole_ring.x, hole_ring.y, p);
        if (hole_loc == 2u) {
            return true;
        }
        if (hole_loc == 1u) {
            return false;
        }
    }
    return true;
}

fn ray_vs_segment_2d_t(origin: vec2<f32>, dir: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let seg = b - a;
    let den = seg.x * (-dir.y) + seg.y * dir.x;
    if (abs(den) < EPS_LEN) {
        return -1.0;
    }
    let rel = origin - a;
    let t = (seg.x * rel.y - seg.y * rel.x) / den;
    let s = (rel.x * (-dir.y) + rel.y * dir.x) / den;
    if (t < -EPS_LEN) {
        return -1.0;
    }
    if (s < -EPS_LEN || s > 1.0 + EPS_LEN) {
        return -1.0;
    }
    return max(t, 0.0);
}

fn ray_vs_prism_hit(
    origin: vec3<f32>,
    dir: vec3<f32>,
    ring_start: u32,
    ring_count: u32,
    base_u: f32,
    roof_u: f32
) -> bool {
    if ((dir.z >= 0.0 && origin.z > roof_u + EPS_LEN)
        || (dir.z <= 0.0 && origin.z < base_u - EPS_LEN)) {
        return false;
    }
    let o2 = origin.xy;
    let d2 = dir.xy;

    for (var r: u32 = 0u; r < ring_count; r = r + 1u) {
        let ring = rings.data[ring_start + r];
        let vert_start = ring.x;
        let vert_count = ring.y;
        if (vert_count < 2u) {
            continue;
        }
        var j: u32 = vert_count - 1u;
        for (var i: u32 = 0u; i < vert_count; i = i + 1u) {
            let a = verts.data[vert_start + j];
            let b = verts.data[vert_start + i];
            let t = ray_vs_segment_2d_t(o2, d2, a, b);
            if (t >= 0.0) {
                let u_hit = origin.z + t * dir.z;
                if (u_hit >= base_u - EPS_LEN && u_hit <= roof_u + EPS_LEN) {
                    return true;
                }
            }
            j = i;
        }
    }

    if (abs(dir.z) >= EPS_DIR) {
        let on_roof = abs(origin.z - roof_u) < EPS_LEN;
        let on_base = abs(origin.z - base_u) < EPS_LEN;
        if (!on_roof || dir.z < 0.0) {
            let t_roof = (roof_u - origin.z) / dir.z;
            if (t_roof >= -EPS_LEN) {
                let p_roof = o2 + t_roof * d2;
                if (point_in_prism_footprint(ring_start, ring_count, p_roof)) {
                    return true;
                }
            }
        }
        if (!on_base || dir.z > 0.0) {
            let t_base = (base_u - origin.z) / dir.z;
            if (t_base >= -EPS_LEN) {
                let p_base = o2 + t_base * d2;
                if (point_in_prism_footprint(ring_start, ring_count, p_base)) {
                    return true;
                }
            }
        }
    }

    return false;
}

fn ray_vs_triangle_hit(origin: vec3<f32>, dir: vec3<f32>, tri_idx: u32) -> bool {
    let base = tri_idx * 3u;
    let a = roof_tris.data[base].xyz;
    let b = roof_tris.data[base + 1u].xyz;
    let c = roof_tris.data[base + 2u].xyz;
    let max_z = max(a.z, max(b.z, c.z));
    let min_z = min(a.z, min(b.z, c.z));
    if ((dir.z >= 0.0 && origin.z > max_z + EPS_LEN)
        || (dir.z <= 0.0 && origin.z < min_z - EPS_LEN)) {
        return false;
    }
    let e1 = b - a;
    let e2 = c - a;
    let pvec = cross(dir, e2);
    let det = dot(e1, pvec);
    if (abs(det) < EPS_DET) {
        return false;
    }
    let inv_det = 1.0 / det;
    let tvec = origin - a;
    let u = dot(tvec, pvec) * inv_det;
    if (u < -BARY_EPS || u > 1.0 + BARY_EPS) {
        return false;
    }
    let qvec = cross(tvec, e1);
    let v = dot(dir, qvec) * inv_det;
    if (v < -BARY_EPS || u + v > 1.0 + BARY_EPS) {
        return false;
    }
    let t = dot(e2, qvec) * inv_det;
    return t > EPS_LEN;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let cell_idx = gid.x;
    let cell_count = header_u32.counts0.x;
    if (cell_idx >= cell_count) {
        return;
    }

    let ray_count = header_u32.counts0.y;
    let prism_count = header_u32.counts0.z;
    let roof_tri_count = header_u32.counts0.w;
    let dem_cols = header_u32.counts1.x;
    let dem_rows = header_u32.counts1.y;
    let flags = header_u32.counts1.z;

    let dt_hours = header_f32.params0.x;
    let sunny_threshold = header_f32.params0.y;
    let dem_e_min = header_f32.params0.z;
    let dem_n_min = header_f32.params0.w;
    let dem_step_m = header_f32.params1.x;
    let terrain_march_step_m = header_f32.params1.y;
    let terrain_max_dist_m = header_f32.params1.z;
    let earth_radius_m = header_f32.params1.w;

    let cell = cells.data[cell_idx];
    let obs = cell.xyz;

    var sunny_samples: u32 = 0u;
    var sum_poa_wm2: f32 = 0.0;

    for (var r_idx: u32 = 0u; r_idx < ray_count; r_idx = r_idx + 1u) {
        let ray = rays.data[r_idx];
        let ray_dir = ray.xyz;
        let clear_poa_wm2 = ray.w;

        if (is_blocked_by_terrain(
            obs,
            ray_dir,
            dem_cols,
            dem_rows,
            flags,
            dem_e_min,
            dem_n_min,
            dem_step_m,
            terrain_march_step_m,
            terrain_max_dist_m,
            earth_radius_m
        )) {
            continue;
        }

        var blocked_by_building: bool = false;
        for (var t_idx: u32 = 0u; t_idx < roof_tri_count; t_idx = t_idx + 1u) {
            if (ray_vs_triangle_hit(obs, ray_dir, t_idx)) {
                blocked_by_building = true;
                break;
            }
        }
        if (blocked_by_building) {
            continue;
        }

        var attenuation: f32 = 1.0;
        var last_veg_obstacle: u32 = 0xffffffffu;

        for (var p_idx: u32 = 0u; p_idx < prism_count; p_idx = p_idx + 1u) {
            let meta = rings.data[p_idx];
            let ring_start = meta.x;
            let ring_count = meta.y;
            let is_building = meta.z;
            let obstacle_idx = meta.w;

            if (is_building == 0u && obstacle_idx == last_veg_obstacle) {
                continue;
            }

            let prism_vals = prisms.data[p_idx];
            if (ray_vs_prism_hit(obs, ray_dir, ring_start, ring_count, prism_vals.x, prism_vals.y)) {
                if (is_building != 0u) {
                    blocked_by_building = true;
                    break;
                }
                last_veg_obstacle = obstacle_idx;
                attenuation = attenuation * prism_vals.z;
            }
        }

        if (blocked_by_building) {
            continue;
        }

        if (attenuation >= sunny_threshold) {
            sunny_samples = sunny_samples + 1u;
        }
        sum_poa_wm2 = sum_poa_wm2 + attenuation * clear_poa_wm2;
    }

    out_cells.data[cell_idx] = vec2<f32>(
        f32(sunny_samples) * dt_hours,
        sum_poa_wm2 * dt_hours
    );
}
"#;
