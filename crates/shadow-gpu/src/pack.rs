//! Deterministic `f32` storage- and uniform-buffer packer for 2D spatial solar grids.

use opensun_data_model::{
    BuildingObstacle, Failure, Footprint, Geometry, OpenSunResult, PhenologyWindow, Position, Scene,
    VegetationObstacle,
};
use opensun_geometry::{
    EPS_LENGTH, LonLatDeg, Triangle3, Vec2, Vec3, build_roof_mesh, enu_to_lon_lat, lon_lat_to_enu,
};
use opensun_solar::{
    DEFAULT_LINKE_TURBIDITY, PlaneOfArrayIrradianceInput, SELF_SHADE_COS_EPS, SunPositionInput,
    SurfaceOrientation, civil_from_days, days_from_civil, plane_of_array_direct_irradiance,
    surface_cos_incidence, surface_normal_enu, try_get_sun_position,
};
use opensun_terrain::{
    DEFAULT_MAX_DISTANCE_METRES, DEFAULT_STEP_METRES, EARTH_RADIUS_M, ElevationGrid, FracTile,
    WEB_MERCATOR_METRES_PER_PIXEL_Z0, sample_elevation, tile_to_lon_lat,
};
use serde::{Deserialize, Serialize};

/// Direct-beam transmission threshold at or above which a sample counts toward `direct_sun_hours`.
pub const SUNNY_TRANSMISSION_THRESHOLD_F32: f32 = 0.5;

/// Bare-crown winter direct-beam transmissivity for leafless deciduous canopies
/// (Konarska et al. 2014, *Agricultural and Forest Meteorology* 184, 247-257).
pub const LEAF_OFF_TRANSMISSION: f64 = 0.55;

/// Maximum resampled ENU DEM dimension per axis (`256 x 256` texels).
pub const MAX_RESAMPLED_DEM_DIM: u32 = 256;

/// Header flag bit 0: terrain horizon march applies standard geodetic refraction (`k = 0.13`).
pub const HEADER_FLAG_TERRAIN_REFRACTION: u32 = 1;

static DUMMY_U32_4: [u32; 4] = [0; 4];
static DUMMY_F32_1: [f32; 1] = [0.0];
static DUMMY_F32_2: [f32; 2] = [0.0; 2];
static DUMMY_F32_4: [f32; 4] = [0.0; 4];
static DUMMY_F32_12: [f32; 12] = [0.0; 12];

/// Input parameters for [`pack_spatial_grid_buffers`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuPackRequest<'a> {
    pub scene: &'a Scene,
    pub terrain: Option<&'a ElevationGrid>,
    pub terrain_step_metres: Option<f64>,
    pub terrain_max_distance_metres: Option<f64>,
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
    pub cols: usize,
    pub rows: usize,
    pub height_above_ground: f64,
    pub start_ms: f64,
    pub end_ms: f64,
    pub interval_minutes: f64,
    pub surface: Option<SurfaceOrientation>,
    pub linke_turbidity: Option<f64>,
}

/// Packed 16-byte-aligned `u32`/`f32` WebGPU buffers for 2D spatial solar grid evaluation.
///
/// Buffer layout matches [`SPATIAL_GRID_WGSL`](crate::wgsl::SPATIAL_GRID_WGSL) `@group(0)`:
/// - `@binding(0)` (`uniform`): `header_u32` (`8` `u32`s = `2 x vec4<u32>`)
///   `[cell_count, ray_count, prism_count, roof_tri_count, dem_cols, dem_rows, flags, 0]`
/// - `@binding(1)` (`uniform`): `header_f32` (`8` `f32`s = `2 x vec4<f32>`)
///   `[dt_hours, sunny_threshold, dem_e_min, dem_n_min, dem_step_m, terrain_march_step_m, terrain_max_dist_m, earth_radius_m]`
/// - `@binding(2)` (`storage, read`): `cells_f32` (`4` `f32`s `[e, n, observer_u, ground_m]` per cell)
/// - `@binding(3)` (`storage, read`): `rays_f32` (`4` `f32`s `[dir_e, dir_n, dir_u, clear_poa_direct_wm2]` per active ray)
/// - `@binding(4)` (`storage, read`): `prisms_f32` (`4` `f32`s `[base_u, roof_u, transmission, 0.0]` per prism)
/// - `@binding(5)` (`storage, read`): `rings_u32` (`vec4<u32>` topology table: indices `0..prism_count` store
///   `[ring_start, ring_count, is_building, obstacle_index]`; indices `prism_count..` store `[vert_start, vert_count, 0, 0]`)
/// - `@binding(6)` (`storage, read`): `verts_f32` (`2` `f32`s `[e, n]` per polygon ring vertex)
/// - `@binding(7)` (`storage, read`): `roof_tris_f32` (`12` `f32`s = `3 x vec4<f32>` per 3D roof or gable-curtain triangle)
/// - `@binding(8)` (`storage, read`): `dem_heights_f32` (`dem_cols * dem_rows` row-major ENU elevations in metres, `NaN` at holes)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuGridBuffers {
    pub cell_count: u32,
    pub ray_count: u32,
    pub dt_hours: f32,
    pub sunny_threshold: f32,
    pub header_u32: Vec<u32>,
    pub header_f32: Vec<f32>,
    pub cells_f32: Vec<f32>,
    pub rays_f32: Vec<f32>,
    pub prisms_f32: Vec<f32>,
    pub rings_u32: Vec<u32>,
    pub verts_f32: Vec<f32>,
    pub roof_tris_f32: Vec<f32>,
    pub dem_heights_f32: Vec<f32>,
}

impl GpuGridBuffers {
    /// Logical prism count from `header_u32[2]`.
    pub fn prism_count(&self) -> u32 {
        self.header_u32.get(2).copied().unwrap_or(0)
    }

    /// Logical 3D roof + gable-curtain triangle count from `header_u32[3]`.
    pub fn roof_tri_count(&self) -> u32 {
        self.header_u32.get(3).copied().unwrap_or(0)
    }

    /// Resampled ENU DEM column count from `header_u32[4]`.
    pub fn dem_cols(&self) -> u32 {
        self.header_u32.get(4).copied().unwrap_or(0)
    }

    /// Resampled ENU DEM row count from `header_u32[5]`.
    pub fn dem_rows(&self) -> u32 {
        self.header_u32.get(5).copied().unwrap_or(0)
    }

    /// Non-empty WebGPU storage-buffer slice for `@binding(2)` (`cells_f32`).
    pub fn cells_binding_f32(&self) -> &[f32] {
        if self.cells_f32.len() >= 4 {
            &self.cells_f32
        } else {
            &DUMMY_F32_4
        }
    }

    /// Non-empty WebGPU storage-buffer slice for `@binding(3)` (`rays_f32`).
    pub fn rays_binding_f32(&self) -> &[f32] {
        if self.rays_f32.len() >= 4 {
            &self.rays_f32
        } else {
            &DUMMY_F32_4
        }
    }

    /// Non-empty WebGPU storage-buffer slice for `@binding(4)` (`prisms_f32`).
    pub fn prisms_binding_f32(&self) -> &[f32] {
        if self.prisms_f32.len() >= 4 {
            &self.prisms_f32
        } else {
            &DUMMY_F32_4
        }
    }

    /// Non-empty WebGPU storage-buffer slice for `@binding(5)` (`rings_u32`).
    pub fn rings_binding_u32(&self) -> &[u32] {
        if self.rings_u32.len() >= 4 {
            &self.rings_u32
        } else {
            &DUMMY_U32_4
        }
    }

    /// Non-empty WebGPU storage-buffer slice for `@binding(6)` (`verts_f32`).
    pub fn verts_binding_f32(&self) -> &[f32] {
        if self.verts_f32.len() >= 2 {
            &self.verts_f32
        } else {
            &DUMMY_F32_2
        }
    }

    /// Non-empty WebGPU storage-buffer slice for `@binding(7)` (`roof_tris_f32`).
    pub fn roof_tris_binding_f32(&self) -> &[f32] {
        if self.roof_tris_f32.len() >= 12 {
            &self.roof_tris_f32
        } else {
            &DUMMY_F32_12
        }
    }

    /// Non-empty WebGPU storage-buffer slice for `@binding(8)` (`dem_heights_f32`).
    pub fn dem_heights_binding_f32(&self) -> &[f32] {
        if !self.dem_heights_f32.is_empty() {
            &self.dem_heights_f32
        } else {
            &DUMMY_F32_1
        }
    }
}

struct RawPrism {
    rings: Vec<Vec<Vec2>>,
    base_u: f32,
    roof_u: f32,
    transmission: f32,
    is_building: u32,
    obstacle_index: u32,
}

fn validate_lon_lat(lon: f64, lat: f64, label: &str) -> OpenSunResult<()> {
    if !lon.is_finite() || !(-180.0..=180.0).contains(&lon) {
        return Err(Failure::malformed(format!(
            "{label}.lon must be finite in [-180, 180] degrees, got {lon}"
        )));
    }
    if !lat.is_finite() || !(-90.0..=90.0).contains(&lat) {
        return Err(Failure::malformed(format!(
            "{label}.lat must be finite in [-90, 90] degrees, got {lat}"
        )));
    }
    Ok(())
}

fn validate_request(req: &GpuPackRequest<'_>) -> OpenSunResult<(u32, f64, f64)> {
    validate_lon_lat(req.scene.origin.lon, req.scene.origin.lat, "scene.origin")?;
    validate_lon_lat(req.west, req.south, "bbox.southWest")?;
    validate_lon_lat(req.east, req.north, "bbox.northEast")?;
    if req.south > req.north {
        return Err(Failure::malformed(format!(
            "south ({}) must be <= north ({})",
            req.south, req.north
        )));
    }
    if req.west > req.east {
        return Err(Failure::malformed(format!(
            "west ({}) must be <= east ({})",
            req.west, req.east
        )));
    }
    if req.cols == 0 || req.rows == 0 {
        return Err(Failure::malformed(format!(
            "cols and rows must be > 0, got {} x {}",
            req.cols, req.rows
        )));
    }
    let Some(total_cells) = req.cols.checked_mul(req.rows) else {
        return Err(Failure::malformed("grid dimensions overflow usize"));
    };
    let Ok(cell_count) = u32::try_from(total_cells) else {
        return Err(Failure::malformed("grid cell count exceeds u32::MAX"));
    };
    if !req.height_above_ground.is_finite() {
        return Err(Failure::malformed(format!(
            "height_above_ground must be finite metres, got {}",
            req.height_above_ground
        )));
    }
    if !req.start_ms.is_finite() || !req.end_ms.is_finite() {
        return Err(Failure::malformed(format!(
            "start_ms and end_ms must be finite UTC epoch milliseconds, got {} and {}",
            req.start_ms, req.end_ms
        )));
    }
    if req.end_ms < req.start_ms {
        return Err(Failure::malformed(format!(
            "end_ms ({}) is before start_ms ({})",
            req.end_ms, req.start_ms
        )));
    }
    if !req.interval_minutes.is_finite() || req.interval_minutes <= 0.0 {
        return Err(Failure::malformed(format!(
            "interval_minutes must be finite and > 0, got {}",
            req.interval_minutes
        )));
    }
    if let Some(surface) = req.surface {
        surface_normal_enu(surface).map_err(Failure::malformed)?;
    }
    if let Some(tl) = req.linke_turbidity
        && (!tl.is_finite() || tl < 1.0)
    {
        return Err(Failure::malformed(format!(
            "linke_turbidity must be finite and >= 1, got {tl}"
        )));
    }
    let step_m = req.terrain_step_metres.unwrap_or(DEFAULT_STEP_METRES);
    let max_dist_m = req
        .terrain_max_distance_metres
        .unwrap_or(DEFAULT_MAX_DISTANCE_METRES);
    if !step_m.is_finite() || !max_dist_m.is_finite() || step_m <= 0.0 || max_dist_m <= 0.0 {
        return Err(Failure::malformed(format!(
            "terrain step and max distance must be finite and > 0, got {step_m} and {max_dist_m}"
        )));
    }
    if step_m > max_dist_m {
        return Err(Failure::malformed(format!(
            "terrain step ({step_m}) exceeds max distance ({max_dist_m})"
        )));
    }
    Ok((cell_count, step_m, max_dist_m))
}

fn ground_at(terrain: Option<&ElevationGrid>, lon: f64, lat: f64) -> OpenSunResult<f64> {
    match terrain {
        None => Ok(0.0),
        Some(grid) => sample_elevation(grid, lon, lat),
    }
}

fn utc_day_of_year(timestamp_ms: f64) -> u16 {
    if !timestamp_ms.is_finite() {
        return 1;
    }
    let days_f = (timestamp_ms / 86_400_000.0).floor();
    if !(-400_000_000.0..=400_000_000.0).contains(&days_f) {
        return 1;
    }
    let days = days_f as i64;
    let (year, _, _) = civil_from_days(days);
    let jan1 = days_from_civil(year, 1, 1);
    (days - jan1 + 1) as u16
}

fn is_leaf_on_day(phenology: PhenologyWindow, day_of_year: u16) -> bool {
    if phenology.leaf_on_start == phenology.leaf_on_end {
        false
    } else if phenology.leaf_on_start < phenology.leaf_on_end {
        day_of_year >= phenology.leaf_on_start && day_of_year < phenology.leaf_on_end
    } else {
        day_of_year >= phenology.leaf_on_start || day_of_year < phenology.leaf_on_end
    }
}

fn resolve_vegetation_transmission(v: &VegetationObstacle, mid_ms: f64) -> f64 {
    let direct = v.transmission.direct.clamp(0.0, 1.0);
    let Some(phenology) = v.phenology else {
        return direct;
    };
    if is_leaf_on_day(phenology, utc_day_of_year(mid_ms)) {
        direct
    } else {
        direct.max(LEAF_OFF_TRANSMISSION)
    }
}

fn to_ring_enu(origin: LonLatDeg, positions: &[Position]) -> OpenSunResult<Vec<Vec2>> {
    let n = positions.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    for p in positions {
        if p.len() < 2 || !p[0].is_finite() || !p[1].is_finite() {
            return Err(Failure::malformed("polygon ring contains invalid position"));
        }
    }
    let closed = n >= 2
        && positions[n - 1][0] == positions[0][0]
        && positions[n - 1][1] == positions[0][1];
    let count = if closed { n - 1 } else { n };
    let mut ring = Vec::with_capacity(count);
    for p in &positions[..count] {
        ring.push(lon_lat_to_enu(
            origin,
            LonLatDeg {
                lon: p[0],
                lat: p[1],
            },
        ));
    }
    Ok(ring)
}

#[allow(clippy::too_many_arguments)]
fn pack_polygon_rings_to_raw_prism(
    origin: LonLatDeg,
    terrain: Option<&ElevationGrid>,
    rings: &[Vec<Position>],
    base_height: f64,
    top_height: f64,
    transmission: f32,
    is_building: u32,
    obstacle_index: u32,
) -> OpenSunResult<(RawPrism, f64)> {
    let Some(outer_positions) = rings.first() else {
        return Err(Failure::malformed("polygon without a valid outer ring"));
    };
    if outer_positions.len() < 4 {
        return Err(Failure::malformed("polygon without a valid outer ring"));
    }
    let anchor = &outer_positions[0];
    if anchor.len() < 2 || !anchor[0].is_finite() || !anchor[1].is_finite() {
        return Err(Failure::malformed("polygon outer ring anchor is invalid"));
    }
    let ground = ground_at(terrain, anchor[0], anchor[1])?;
    let outer = to_ring_enu(origin, outer_positions)?;
    if outer.len() < 3 {
        return Err(Failure::malformed("polygon outer ring has fewer than 3 vertices"));
    }
    let mut all_rings = Vec::with_capacity(rings.len());
    all_rings.push(outer);
    for hole_positions in &rings[1..] {
        let hole = to_ring_enu(origin, hole_positions)?;
        if hole.len() >= 3 {
            all_rings.push(hole);
        }
    }
    Ok((
        RawPrism {
            rings: all_rings,
            base_u: (ground + base_height) as f32,
            roof_u: (ground + top_height) as f32,
            transmission,
            is_building,
            obstacle_index,
        },
        ground,
    ))
}

fn triangle_is_non_degenerate(tri: &Triangle3) -> bool {
    let e1e = tri.b.e - tri.a.e;
    let e1n = tri.b.n - tri.a.n;
    let e1u = tri.b.u - tri.a.u;
    let e2e = tri.c.e - tri.a.e;
    let e2n = tri.c.n - tri.a.n;
    let e2u = tri.c.u - tri.a.u;
    let ce = e1n * e2u - e1u * e2n;
    let cn = e1u * e2e - e1e * e2u;
    let cu = e1e * e2n - e1n * e2e;
    let area2_sq = ce * ce + cn * cn + cu * cu;
    let min_area2 = EPS_LENGTH * EPS_LENGTH;
    area2_sq > min_area2 * min_area2
}

fn push_triangle_vec4x3(buf: &mut Vec<f32>, tri: &Triangle3) -> bool {
    if !triangle_is_non_degenerate(tri) {
        return false;
    }
    buf.extend_from_slice(&[
        tri.a.e as f32,
        tri.a.n as f32,
        tri.a.u as f32,
        0.0,
        tri.b.e as f32,
        tri.b.n as f32,
        tri.b.u as f32,
        0.0,
        tri.c.e as f32,
        tri.c.n as f32,
        tri.c.u as f32,
        0.0,
    ]);
    true
}

fn pack_building_roof_tris(
    origin: LonLatDeg,
    building: &BuildingObstacle,
    ground_m: f64,
    roof_tris_f32: &mut Vec<f32>,
) -> OpenSunResult<u32> {
    let Some(roof) = &building.roof else {
        return Ok(0);
    };
    if roof.faces_3d.is_empty() {
        return Ok(0);
    }

    let base_u = ground_m + building.base_height;
    let eaves_u = ground_m + building.roof_height;
    let default_rel_z = building.roof_height - building.base_height;

    let mut rings_3d: Vec<Vec<Vec3>> = Vec::with_capacity(roof.faces_3d.len());
    for face in &roof.faces_3d {
        for ring in face {
            for pos in ring {
                if pos.len() < 2 || !pos[0].is_finite() || !pos[1].is_finite() {
                    return Err(Failure::malformed("roof faces_3d ring contains invalid position"));
                }
                if let Some(&z) = pos.get(2)
                    && !z.is_finite()
                {
                    return Err(Failure::malformed("roof faces_3d ring contains non-finite height"));
                }
            }
        }
        let Some(outer) = face.first() else {
            continue;
        };
        if outer.len() < 3 {
            continue;
        }
        let n = outer.len();
        let closed = n >= 4
            && outer[n - 1][0] == outer[0][0]
            && outer[n - 1][1] == outer[0][1]
            && outer[n - 1].get(2) == outer[0].get(2);
        let count = if closed { n - 1 } else { n };
        if count < 3 {
            continue;
        }
        let mut ring3 = Vec::with_capacity(count);
        for pos in &outer[..count] {
            let enu = lon_lat_to_enu(
                origin,
                LonLatDeg {
                    lon: pos[0],
                    lat: pos[1],
                },
            );
            let rel_z = pos.get(2).copied().unwrap_or(default_rel_z);
            ring3.push(Vec3 {
                e: enu.e,
                n: enu.n,
                u: base_u + rel_z,
            });
        }
        rings_3d.push(ring3);
    }

    if rings_3d.is_empty() {
        return Ok(0);
    }

    let mesh = build_roof_mesh(&rings_3d);
    let mut added: u32 = 0;

    for tri in &mesh.triangles {
        if push_triangle_vec4x3(roof_tris_f32, tri) {
            added += 1;
        }
    }

    for &(a, b) in &mesh.edges_3d {
        if a.u.max(b.u) <= eaves_u + EPS_LENGTH {
            continue;
        }
        let ae = Vec3 {
            e: a.e,
            n: a.n,
            u: eaves_u,
        };
        let be = Vec3 {
            e: b.e,
            n: b.n,
            u: eaves_u,
        };
        let t1 = Triangle3 { a: ae, b: be, c: b };
        let t2 = Triangle3 { a: ae, b, c: a };
        if push_triangle_vec4x3(roof_tris_f32, &t1) {
            added += 1;
        }
        if push_triangle_vec4x3(roof_tris_f32, &t2) {
            added += 1;
        }
    }

    Ok(added)
}

struct ResampledDem {
    cols: u32,
    rows: u32,
    e_min: f32,
    n_min: f32,
    step_m: f32,
    heights: Vec<f32>,
}

fn covered_dem_enu_bounds(origin: LonLatDeg, grid: &ElevationGrid) -> Option<(f64, f64, f64, f64)> {
    let mut e_min = f64::INFINITY;
    let mut e_max = f64::NEG_INFINITY;
    let mut n_min = f64::INFINITY;
    let mut n_max = f64::NEG_INFINITY;

    for key in grid.tiles.keys() {
        let Some((xs, ys)) = key.split_once('/') else {
            continue;
        };
        let (Ok(tx), Ok(ty)) = (xs.parse::<i64>(), ys.parse::<i64>()) else {
            continue;
        };
        for dy in [0.0, 1.0] {
            for dx in [0.0, 1.0] {
                let ll = tile_to_lon_lat(FracTile {
                    z: grid.zoom,
                    x: (tx as f64) + dx,
                    y: (ty as f64) + dy,
                });
                let enu = lon_lat_to_enu(origin, ll);
                if enu.e.is_finite() && enu.n.is_finite() {
                    e_min = e_min.min(enu.e);
                    e_max = e_max.max(enu.e);
                    n_min = n_min.min(enu.n);
                    n_max = n_max.max(enu.n);
                }
            }
        }
    }

    if e_min.is_finite() && e_max.is_finite() && n_min.is_finite() && n_max.is_finite() {
        Some((e_min, e_max, n_min, n_max))
    } else {
        None
    }
}

fn grid_pixel_resolution_metres(grid: &ElevationGrid, latitude_degrees: f64) -> f64 {
    let tile_size = f64::from(grid.tile_size.max(1));
    let m_per_px_256 = (WEB_MERCATOR_METRES_PER_PIXEL_Z0
        * latitude_degrees.to_radians().cos().abs())
        / 2.0_f64.powi(grid.zoom as i32);
    m_per_px_256 * (256.0 / tile_size)
}

#[allow(clippy::too_many_arguments)]
fn resample_dem_to_enu(
    origin: LonLatDeg,
    center_lat: f64,
    grid: &ElevationGrid,
    cell_e_min: f64,
    cell_e_max: f64,
    cell_n_min: f64,
    cell_n_max: f64,
    march_step_m: f64,
    max_dist_m: f64,
) -> OpenSunResult<ResampledDem> {
    let req_e_min = cell_e_min - max_dist_m;
    let req_e_max = cell_e_max + max_dist_m;
    let req_n_min = cell_n_min - max_dist_m;
    let req_n_max = cell_n_max + max_dist_m;

    let (box_e_min, box_e_max, box_n_min, box_n_max) =
        if let Some((cov_e0, cov_e1, cov_n0, cov_n1)) = covered_dem_enu_bounds(origin, grid) {
            // Leave a 1-step margin around covered tiles so horizon marches reaching a tile edge
            // hit an uncovered NaN border texel or grid boundary cleanly.
            let margin = march_step_m;
            (
                req_e_min.max(cov_e0 - margin).min(cell_e_min),
                req_e_max.min(cov_e1 + margin).max(cell_e_max),
                req_n_min.max(cov_n0 - margin).min(cell_n_min),
                req_n_max.min(cov_n1 + margin).max(cell_n_max),
            )
        } else {
            (req_e_min, req_e_max, req_n_min, req_n_max)
        };

    let span_e = (box_e_max - box_e_min).max(1.0);
    let span_n = (box_n_max - box_n_min).max(1.0);
    let max_span = span_e.max(span_n);

    let native_res = grid_pixel_resolution_metres(grid, center_lat);
    let min_intervals = f64::from(MAX_RESAMPLED_DEM_DIM - 2);
    let step_m = (native_res * 0.5)
        .max(1.0)
        .max(max_span / min_intervals);

    let cols = (((span_e / step_m).ceil() as u32) + 1).clamp(2, MAX_RESAMPLED_DEM_DIM);
    let rows = (((span_n / step_m).ceil() as u32) + 1).clamp(2, MAX_RESAMPLED_DEM_DIM);

    let mut heights = Vec::with_capacity((cols * rows) as usize);
    for r in 0..rows {
        let n = box_n_min + f64::from(r) * step_m;
        for c in 0..cols {
            let e = box_e_min + f64::from(c) * step_m;
            let ll = enu_to_lon_lat(origin, Vec2 { e, n });
            match sample_elevation(grid, ll.lon, ll.lat) {
                Ok(h) => heights.push(h as f32),
                Err(Failure::DataLimitation { .. }) => heights.push(f32::NAN),
                Err(err) => return Err(err),
            }
        }
    }

    Ok(ResampledDem {
        cols,
        rows,
        e_min: box_e_min as f32,
        n_min: box_n_min as f32,
        step_m: step_m as f32,
        heights,
    })
}

/// Deterministically pack scene geometry, resampled ENU terrain, cell observers, and active
/// clear-sky solar rays into 16-byte-aligned `u32`/`f32` WebGPU buffers.
pub fn pack_spatial_grid_buffers(request: &GpuPackRequest<'_>) -> OpenSunResult<GpuGridBuffers> {
    let (cell_count, terrain_march_step_m, terrain_max_dist_m) = validate_request(request)?;

    let origin = LonLatDeg {
        lon: request.scene.origin.lon,
        lat: request.scene.origin.lat,
    };

    // 1. Pack cells in row-major order (`row in 0..rows`, `col in 0..cols`).
    let mut cells_f32 = Vec::with_capacity((cell_count as usize) * 4);
    let mut cell_e_min = f64::INFINITY;
    let mut cell_e_max = f64::NEG_INFINITY;
    let mut cell_n_min = f64::INFINITY;
    let mut cell_n_max = f64::NEG_INFINITY;

    let lat_span = request.north - request.south;
    let lon_span = request.east - request.west;
    let rows_f = request.rows as f64;
    let cols_f = request.cols as f64;

    for row in 0..request.rows {
        let lat = request.south + ((row as f64 + 0.5) / rows_f) * lat_span;
        for col in 0..request.cols {
            let lon = request.west + ((col as f64 + 0.5) / cols_f) * lon_span;
            let enu = lon_lat_to_enu(origin, LonLatDeg { lon, lat });
            let ground_m = ground_at(request.terrain, lon, lat)?;
            let observer_u = ground_m + request.height_above_ground;

            cell_e_min = cell_e_min.min(enu.e);
            cell_e_max = cell_e_max.max(enu.e);
            cell_n_min = cell_n_min.min(enu.n);
            cell_n_max = cell_n_max.max(enu.n);

            cells_f32.extend_from_slice(&[
                enu.e as f32,
                enu.n as f32,
                observer_u as f32,
                ground_m as f32,
            ]);
        }
    }

    // 2. Pack active solar rays (`altitude > 0` and `cos_inc > SELF_SHADE_COS_EPS`) at grid center.
    let center_lon = 0.5 * (request.west + request.east);
    let center_lat = 0.5 * (request.south + request.north);
    let center_ground_m = ground_at(request.terrain, center_lon, center_lat)?;
    let elevation_metres = center_ground_m.max(0.0);
    let linke_turbidity = request.linke_turbidity.unwrap_or(DEFAULT_LINKE_TURBIDITY);

    let step_ms = request.interval_minutes * 60_000.0;
    let dt_hours = (request.interval_minutes / 60.0) as f32;

    let mut rays_f32 = Vec::new();
    let mut ray_count: u32 = 0;
    let mut k: usize = 0;
    loop {
        let t_k = request.start_ms + ((k as f64) * step_ms).round();
        if t_k > request.end_ms {
            break;
        }
        let pos = try_get_sun_position(SunPositionInput {
            latitude: center_lat,
            longitude: center_lon,
            timestamp: t_k,
        })
        .map_err(Failure::malformed)?;

        if pos.altitude > 0.0 {
            let cos_inc = surface_cos_incidence(pos.altitude, pos.azimuth, request.surface)
                .map_err(Failure::malformed)?;
            if cos_inc > SELF_SHADE_COS_EPS {
                let poa = plane_of_array_direct_irradiance(PlaneOfArrayIrradianceInput {
                    altitude_rad: pos.altitude,
                    azimuth_rad: pos.azimuth,
                    attenuation: 1.0,
                    surface: request.surface,
                    earth_sun_distance_au: pos.earth_sun_distance_au,
                    elevation_metres,
                    linke_turbidity,
                })
                .map_err(Failure::malformed)?;

                rays_f32.extend_from_slice(&[
                    pos.direction_enu.e as f32,
                    pos.direction_enu.n as f32,
                    pos.direction_enu.u as f32,
                    poa.poa_direct_wm2 as f32,
                ]);
                ray_count = ray_count
                    .checked_add(1)
                    .ok_or_else(|| Failure::malformed("active ray count exceeds u32::MAX"))?;
            }
        }
        k += 1;
    }

    // 3. Sort buildings & vegetation deterministically by obstacle ID, pack prisms + 3D roof meshes.
    let mut sorted_buildings: Vec<(usize, &BuildingObstacle)> =
        request.scene.buildings.iter().enumerate().collect();
    sorted_buildings.sort_by(|(ia, a), (ib, b)| a.id.cmp(&b.id).then_with(|| ia.cmp(ib)));

    let mut sorted_vegetation: Vec<(usize, &VegetationObstacle)> =
        request.scene.vegetation.iter().enumerate().collect();
    sorted_vegetation.sort_by(|(ia, a), (ib, b)| a.id.cmp(&b.id).then_with(|| ia.cmp(ib)));

    let mut raw_prisms: Vec<RawPrism> = Vec::new();
    let mut roof_tris_f32: Vec<f32> = Vec::new();
    let mut roof_tri_count: u32 = 0;
    let mut next_obstacle_index: u32 = 0;

    for (_, b) in sorted_buildings {
        let obs_idx = next_obstacle_index;
        next_obstacle_index = next_obstacle_index
            .checked_add(1)
            .ok_or_else(|| Failure::malformed("obstacle count exceeds u32::MAX"))?;

        let mut building_ground: Option<f64> = None;
        match &b.footprint {
            Footprint::Polygon(rings) => {
                let (prism, g) = pack_polygon_rings_to_raw_prism(
                    origin,
                    request.terrain,
                    rings,
                    b.base_height,
                    b.roof_height,
                    0.0,
                    1,
                    obs_idx,
                )?;
                building_ground = Some(g);
                raw_prisms.push(prism);
            }
            Footprint::MultiPolygon(polys) => {
                for rings in polys {
                    let (prism, g) = pack_polygon_rings_to_raw_prism(
                        origin,
                        request.terrain,
                        rings,
                        b.base_height,
                        b.roof_height,
                        0.0,
                        1,
                        obs_idx,
                    )?;
                    if building_ground.is_none() {
                        building_ground = Some(g);
                    }
                    raw_prisms.push(prism);
                }
            }
        }

        let added_tris = pack_building_roof_tris(
            origin,
            b,
            building_ground.unwrap_or(0.0),
            &mut roof_tris_f32,
        )?;
        roof_tri_count = roof_tri_count
            .checked_add(added_tris)
            .ok_or_else(|| Failure::malformed("roof triangle count exceeds u32::MAX"))?;
    }

    let mid_ms = 0.5 * (request.start_ms + request.end_ms);
    for (_, v) in sorted_vegetation {
        let eff_transmission = resolve_vegetation_transmission(v, mid_ms);
        if eff_transmission >= 1.0 {
            continue;
        }
        let trans_f32 = eff_transmission as f32;
        match &v.geometry {
            Geometry::Point(_) | Geometry::LineString(_) => continue,
            Geometry::Polygon(rings) => {
                let obs_idx = next_obstacle_index;
                next_obstacle_index = next_obstacle_index
                    .checked_add(1)
                    .ok_or_else(|| Failure::malformed("obstacle count exceeds u32::MAX"))?;
                let (prism, _) = pack_polygon_rings_to_raw_prism(
                    origin,
                    request.terrain,
                    rings,
                    v.base_height,
                    v.top_height,
                    trans_f32,
                    0,
                    obs_idx,
                )?;
                raw_prisms.push(prism);
            }
            Geometry::MultiPolygon(polys) => {
                if polys.is_empty() {
                    continue;
                }
                let obs_idx = next_obstacle_index;
                next_obstacle_index = next_obstacle_index
                    .checked_add(1)
                    .ok_or_else(|| Failure::malformed("obstacle count exceeds u32::MAX"))?;
                for rings in polys {
                    let (prism, _) = pack_polygon_rings_to_raw_prism(
                        origin,
                        request.terrain,
                        rings,
                        v.base_height,
                        v.top_height,
                        trans_f32,
                        0,
                        obs_idx,
                    )?;
                    raw_prisms.push(prism);
                }
            }
        }
    }

    let prism_count = u32::try_from(raw_prisms.len())
        .map_err(|_| Failure::malformed("prism count exceeds u32::MAX"))?;
    let total_rings: usize = raw_prisms.iter().map(|p| p.rings.len()).sum();
    let total_verts: usize = raw_prisms
        .iter()
        .flat_map(|p| p.rings.iter())
        .map(Vec::len)
        .sum();

    let mut prisms_f32 = Vec::with_capacity(raw_prisms.len().max(1) * 4);
    let mut prism_meta_part = Vec::with_capacity(raw_prisms.len() * 4);
    let mut ring_desc_part = Vec::with_capacity(total_rings * 4);
    let mut verts_f32 = Vec::with_capacity(total_verts.max(1) * 2);

    let mut current_ring_entry = prism_count;
    let mut current_vert_idx: u32 = 0;

    for prism in &raw_prisms {
        let ring_count = u32::try_from(prism.rings.len())
            .map_err(|_| Failure::malformed("prism ring count exceeds u32::MAX"))?;
        prism_meta_part.extend_from_slice(&[
            current_ring_entry,
            ring_count,
            prism.is_building,
            prism.obstacle_index,
        ]);
        current_ring_entry = current_ring_entry
            .checked_add(ring_count)
            .ok_or_else(|| Failure::malformed("ring table index exceeds u32::MAX"))?;

        prisms_f32.extend_from_slice(&[prism.base_u, prism.roof_u, prism.transmission, 0.0]);

        for ring in &prism.rings {
            let vert_count = u32::try_from(ring.len())
                .map_err(|_| Failure::malformed("ring vertex count exceeds u32::MAX"))?;
            ring_desc_part.extend_from_slice(&[current_vert_idx, vert_count, 0, 0]);
            current_vert_idx = current_vert_idx
                .checked_add(vert_count)
                .ok_or_else(|| Failure::malformed("vertex index exceeds u32::MAX"))?;
            for v in ring {
                verts_f32.extend_from_slice(&[v.e as f32, v.n as f32]);
            }
        }
    }

    let mut rings_u32 = Vec::with_capacity((prism_meta_part.len() + ring_desc_part.len()).max(4));
    rings_u32.extend_from_slice(&prism_meta_part);
    rings_u32.extend_from_slice(&ring_desc_part);

    // 4. Resample DEM onto regular ENU height grid when terrain is supplied.
    let (dem_cols, dem_rows, dem_e_min, dem_n_min, dem_step_m, mut dem_heights_f32, flags) =
        if let Some(grid) = request.terrain {
            let resampled = resample_dem_to_enu(
                origin,
                center_lat,
                grid,
                cell_e_min,
                cell_e_max,
                cell_n_min,
                cell_n_max,
                terrain_march_step_m,
                terrain_max_dist_m,
            )?;
            (
                resampled.cols,
                resampled.rows,
                resampled.e_min,
                resampled.n_min,
                resampled.step_m,
                resampled.heights,
                HEADER_FLAG_TERRAIN_REFRACTION,
            )
        } else {
            (0, 0, 0.0_f32, 0.0_f32, 0.0_f32, vec![0.0_f32], 0)
        };

    // Ensure every WebGPU storage buffer has at least 1 dummy element when its logical count is 0.
    if rays_f32.is_empty() {
        rays_f32.extend_from_slice(&DUMMY_F32_4);
    }
    if prisms_f32.is_empty() {
        prisms_f32.extend_from_slice(&DUMMY_F32_4);
    }
    if rings_u32.is_empty() {
        rings_u32.extend_from_slice(&DUMMY_U32_4);
    }
    if verts_f32.is_empty() {
        verts_f32.extend_from_slice(&DUMMY_F32_2);
    }
    if roof_tris_f32.is_empty() {
        roof_tris_f32.extend_from_slice(&DUMMY_F32_12);
    }
    if dem_heights_f32.is_empty() {
        dem_heights_f32.extend_from_slice(&DUMMY_F32_1);
    }

    let sunny_threshold = SUNNY_TRANSMISSION_THRESHOLD_F32;
    let header_u32 = vec![
        cell_count,
        ray_count,
        prism_count,
        roof_tri_count,
        dem_cols,
        dem_rows,
        flags,
        0,
    ];
    let header_f32 = vec![
        dt_hours,
        sunny_threshold,
        dem_e_min,
        dem_n_min,
        dem_step_m,
        terrain_march_step_m as f32,
        terrain_max_dist_m as f32,
        EARTH_RADIUS_M as f32,
    ];

    Ok(GpuGridBuffers {
        cell_count,
        ray_count,
        dt_hours,
        sunny_threshold,
        header_u32,
        header_f32,
        cells_f32,
        rays_f32,
        prisms_f32,
        rings_u32,
        verts_f32,
        roof_tris_f32,
        dem_heights_f32,
    })
}
