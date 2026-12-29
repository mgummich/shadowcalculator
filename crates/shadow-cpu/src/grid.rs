//! Deterministic 2D spatial solar exposure and Global Tilted Irradiation (GTI) heatmap grid.

use crate::bvh::RayAccel;
use crate::exposure::LimitationCollector;
use crate::scene::{
    Observer, TerrainInput, prepare_scene, resolve_obstacle_transmission, validate_lon_lat,
};
use crate::svf::{SkyViewOptions, sky_view_with_prepared};
use crate::visibility::{
    ResolvedSun, SUNNY_TRANSMISSION_THRESHOLD, When, observer_position_and_ground,
    resolve_sun_at_coords, sun_direction_enu,
};
pub use opensun_data_model::MAX_SPATIAL_GRID_CELLS;
use opensun_data_model::{Failure, OpenSunResult, Scene};
use opensun_geometry::Vec3;
use opensun_solar::{
    ClearSkyDniInput, DEFAULT_ALBEDO, DEFAULT_LINKE_TURBIDITY, MAX_TEMPORAL_SAMPLES,
    MIN_TEMPORAL_INTERVAL_MINUTES, SELF_SHADE_COS_EPS, SurfaceOrientation,
    clear_sky_ghi_and_dni_ineichen, extraterrestrial_normal_irradiance, surface_cos_incidence,
    surface_normal_enu,
};
use opensun_terrain::{HorizonMarchOptions, is_sun_blocked_by_terrain, march_terrain_horizon};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const FAST_SVF_CELL_THRESHOLD: usize = 256;

/// Geographic WGS84 bounding box in degrees (`south < north`, `west < east`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpatialGridBBox {
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
}

/// Parameters for [`spatial_exposure_grid`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpatialGridRequest {
    pub bbox: SpatialGridBBox,
    pub cols: usize,
    pub rows: usize,
    pub height_above_ground: f64,
    pub start: f64,
    pub end: f64,
    pub interval_minutes: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfaceOrientation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linke_turbidity: Option<f64>,
}

/// Per-cell exposure, direct & global irradiation, and horizontal sky view factor.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpatialGridCell {
    pub col: usize,
    pub row: usize,
    pub lon: f64,
    pub lat: f64,
    pub direct_sun_hours: f64,
    pub direct_irradiation_wh_per_m2: f64,
    pub global_irradiation_wh_per_m2: f64,
    pub svf_horizontal: f64,
    pub svf_surface: f64,
}

/// Row-major 2D spatial exposure & irradiation grid result with summary statistics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpatialGridResult {
    pub bbox: SpatialGridBBox,
    pub cols: usize,
    pub rows: usize,
    pub interval_minutes: f64,
    pub sample_count: usize,
    pub cells: Vec<SpatialGridCell>,
    pub min_direct_sun_hours: f64,
    pub max_direct_sun_hours: f64,
    pub mean_direct_sun_hours: f64,
    pub min_global_irradiation_wh_per_m2: f64,
    pub max_global_irradiation_wh_per_m2: f64,
    pub limitations: Vec<Failure>,
}

fn validate_grid_request(request: &SpatialGridRequest) -> OpenSunResult<usize> {
    validate_lon_lat(request.bbox.west, request.bbox.south, "bbox.southWest")?;
    validate_lon_lat(request.bbox.east, request.bbox.north, "bbox.northEast")?;
    if request.bbox.south >= request.bbox.north {
        return Err(Failure::malformed(format!(
            "bbox.south ({}) must be strictly less than bbox.north ({})",
            request.bbox.south, request.bbox.north
        )));
    }
    if request.bbox.west >= request.bbox.east {
        return Err(Failure::malformed(format!(
            "bbox.west ({}) must be strictly less than bbox.east ({})",
            request.bbox.west, request.bbox.east
        )));
    }
    if request.cols == 0 || request.rows == 0 {
        return Err(Failure::malformed(format!(
            "cols and rows must be > 0, got {} x {}",
            request.cols, request.rows
        )));
    }
    let Some(cell_count) = request.cols.checked_mul(request.rows) else {
        return Err(Failure::malformed("cols * rows overflowed usize"));
    };
    if cell_count > MAX_SPATIAL_GRID_CELLS {
        return Err(Failure::malformed(format!(
            "cols * rows ({cell_count}) exceeds maximum {MAX_SPATIAL_GRID_CELLS}"
        )));
    }
    if !request.height_above_ground.is_finite() {
        return Err(Failure::malformed(format!(
            "height_above_ground must be finite metres, got {}",
            request.height_above_ground
        )));
    }
    if let Some(surface) = request.surface {
        surface_normal_enu(surface).map_err(Failure::malformed)?;
    }
    if let Some(tl) = request.linke_turbidity
        && (!tl.is_finite() || tl < 1.0)
    {
        return Err(Failure::malformed(format!(
            "linke_turbidity must be finite and >= 1, got {tl}"
        )));
    }
    if !request.interval_minutes.is_finite()
        || request.interval_minutes < MIN_TEMPORAL_INTERVAL_MINUTES
    {
        return Err(Failure::malformed(format!(
            "intervalMinutes must be finite and >= {MIN_TEMPORAL_INTERVAL_MINUTES} min (1 s), got {}",
            request.interval_minutes
        )));
    }
    if !request.start.is_finite() || !request.end.is_finite() {
        return Err(Failure::malformed(format!(
            "start and end must be finite UTC epoch milliseconds, got {} and {}",
            request.start, request.end
        )));
    }
    if request.end < request.start {
        return Err(Failure::malformed(format!(
            "end {} is before start {}",
            request.end, request.start
        )));
    }
    let step_ms = request.interval_minutes * 60_000.0;
    let estimated_samples = ((request.end - request.start) / step_ms).floor() + 1.0;
    if !estimated_samples.is_finite() || estimated_samples > (MAX_TEMPORAL_SAMPLES as f64) {
        return Err(Failure::malformed(format!(
            "temporal window requires {estimated_samples:.0} samples, exceeding maximum {MAX_TEMPORAL_SAMPLES}"
        )));
    }
    Ok(cell_count)
}

#[derive(Debug, Clone, Copy)]
struct ElevationClearSky {
    dni_wm2: f64,
    dhi_wm2: f64,
    ai: f64,
}

#[derive(Debug, Clone, Copy)]
struct PrecomputedGridSample {
    resolved: ResolvedSun,
    dir: Vec3,
    cos_pos: f64,
    sin_alt: f64,
    rb: f64,
    self_shaded: bool,
    e0n: f64,
    cached_elev: Option<(u64, ElevationClearSky)>,
}

impl PrecomputedGridSample {
    fn new(resolved: ResolvedSun, surface: Option<SurfaceOrientation>) -> OpenSunResult<Self> {
        let sun = resolved.sun;
        let cos_inc = surface_cos_incidence(sun.altitude_rad, sun.azimuth_rad, surface)
            .map_err(Failure::malformed)?;
        let tilt_rad = surface.map_or(0.0, |s| s.tilt_rad);
        let self_shaded = tilt_rad > 0.0 && cos_inc <= SELF_SHADE_COS_EPS;
        let cos_pos = if cos_inc <= SELF_SHADE_COS_EPS {
            0.0
        } else {
            cos_inc
        };
        let sin_alt = sun.altitude_rad.sin();
        let rb = if tilt_rad == 0.0 {
            1.0
        } else {
            let min_sin_alt = (5.0 * PI / 180.0).sin();
            cos_pos / sin_alt.max(min_sin_alt)
        };
        let e0n = extraterrestrial_normal_irradiance(resolved.earth_sun_distance_au)
            .map_err(Failure::malformed)?;
        Ok(Self {
            resolved,
            dir: sun_direction_enu(sun),
            cos_pos,
            sin_alt,
            rb,
            self_shaded,
            e0n,
            cached_elev: None,
        })
    }

    #[inline]
    fn clear_sky_at(
        &mut self,
        elevation_metres: f64,
        linke_turbidity: f64,
    ) -> OpenSunResult<ElevationClearSky> {
        let elev_bits = elevation_metres.to_bits();
        if let Some((bits, cached)) = self.cached_elev
            && bits == elev_bits
        {
            return Ok(cached);
        }
        let cs_input = ClearSkyDniInput {
            altitude_rad: self.resolved.sun.altitude_rad,
            earth_sun_distance_au: self.resolved.earth_sun_distance_au,
            elevation_metres,
            linke_turbidity,
        };
        let (ghi_wm2, dni_wm2) =
            clear_sky_ghi_and_dni_ineichen(cs_input).map_err(Failure::malformed)?;
        let dhi_wm2 = (ghi_wm2 - dni_wm2 * self.sin_alt).max(0.0);
        let ai = (dni_wm2 / self.e0n).clamp(0.0, 1.0);
        let terms = ElevationClearSky {
            dni_wm2,
            dhi_wm2,
            ai,
        };
        self.cached_elev = Some((elev_bits, terms));
        Ok(terms)
    }
}

/// Evaluate a deterministic row-major 2D spatial heatmap grid of direct-sun hours,
/// direct POA irradiation, Global Tilted Irradiation (GTI), and horizontal SVF.
pub fn spatial_exposure_grid(
    scene: &Scene,
    request: &SpatialGridRequest,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<SpatialGridResult> {
    let cell_count = validate_grid_request(request)?;
    let prepared = prepare_scene(scene, terrain)?;
    let accel = prepared.accel();

    let center_lon = 0.5 * (request.bbox.west + request.bbox.east);
    let center_lat = 0.5 * (request.bbox.south + request.bbox.north);
    let step_ms = request.interval_minutes * 60_000.0;
    let dt_hours = request.interval_minutes / 60.0;
    let linke_turbidity = request.linke_turbidity.unwrap_or(DEFAULT_LINKE_TURBIDITY);
    let tilt_rad = request.surface.map_or(0.0, |s| s.tilt_rad);
    let ground_vf = ((1.0 - tilt_rad.cos()) * 0.5).max(0.0);

    let mut samples: Vec<ResolvedSun> = Vec::new();
    for k in 0..=MAX_TEMPORAL_SAMPLES {
        let t = request.start + ((k as f64) * step_ms).round();
        if t > request.end {
            break;
        }
        samples.push(resolve_sun_at_coords(
            center_lon,
            center_lat,
            When::Timestamp(t),
        )?);
    }
    let sample_count = samples.len();
    let mut daytime_samples: Vec<PrecomputedGridSample> = Vec::new();
    for s in samples {
        if s.sun.altitude_rad > 0.0 {
            daytime_samples.push(PrecomputedGridSample::new(s, request.surface)?);
        }
    }

    let svf_opts = if cell_count > FAST_SVF_CELL_THRESHOLD {
        SkyViewOptions {
            azimuth_divisions: 18,
            altitude_divisions: 6,
        }
    } else {
        SkyViewOptions::default()
    };
    let mid_ts = 0.5 * (request.start + request.end);

    let mut collector = LimitationCollector::default();
    collector.record_all(prepared.limitations.iter().cloned());

    let cols_f = request.cols as f64;
    let rows_f = request.rows as f64;
    let lon_span = request.bbox.east - request.bbox.west;
    let lat_span = request.bbox.north - request.bbox.south;

    let mut cells = Vec::with_capacity(cell_count);
    let mut hit_veg_indices = Vec::new();
    let mut min_direct_sun_hours = f64::INFINITY;
    let mut max_direct_sun_hours = f64::NEG_INFINITY;
    let mut sum_direct_sun_hours = 0.0_f64;
    let mut min_global_irradiation_wh_per_m2 = f64::INFINITY;
    let mut max_global_irradiation_wh_per_m2 = f64::NEG_INFINITY;

    for row in 0..request.rows {
        let lat = request.bbox.south + ((row as f64) + 0.5) * lat_span / rows_f;
        for col in 0..request.cols {
            let lon = request.bbox.west + ((col as f64) + 0.5) * lon_span / cols_f;
            let observer = Observer {
                lon,
                lat,
                height_above_ground: request.height_above_ground,
                surface: request.surface,
                linke_turbidity: request.linke_turbidity,
            };
            let (origin, ground_m) = observer_position_and_ground(scene, &observer, terrain)?;
            let elevation_metres = ground_m.max(0.0);
            let svf = sky_view_with_prepared(
                &prepared,
                origin,
                &observer,
                Some(mid_ts),
                svf_opts,
                terrain,
            )?;
            let svf_h = svf.svf_horizontal;
            let svf_s = svf.svf_surface;

            let mut sunny_samples: usize = 0;
            let mut sum_direct_wm2 = 0.0_f64;
            let mut sum_global_wm2 = 0.0_f64;

            for sample in &mut daytime_samples {
                let attenuation = if sample.self_shaded {
                    0.0
                } else {
                    let terrain_blocked = if let Some(t) = terrain {
                        let mut opts = HorizonMarchOptions::new(
                            lon,
                            lat,
                            request.height_above_ground,
                            sample.resolved.sun.azimuth_rad,
                        );
                        if let Some(step) = t.step_metres {
                            opts.step_metres = step;
                        }
                        if let Some(max_dist) = t.max_distance_metres {
                            opts.max_distance_metres = max_dist;
                        }
                        let horizon = march_terrain_horizon(&t.grid, &opts)?;
                        if let Some(trunc) = horizon.truncation.clone() {
                            collector.record(trunc);
                        }
                        is_sun_blocked_by_terrain(&horizon, sample.resolved.sun.altitude_rad)
                    } else {
                        false
                    };

                    if terrain_blocked {
                        0.0
                    } else {
                        let ray = RayAccel::new(origin, sample.dir);
                        if accel.buildings.any_hit(&prepared.buildings, &ray) {
                            0.0
                        } else if prepared.vegetation.is_empty() {
                            1.0
                        } else {
                            accel.vegetation.collect_hits(
                                &prepared.vegetation,
                                &ray,
                                &mut hit_veg_indices,
                            );
                            let mut att = 1.0;
                            for &v_idx in &hit_veg_indices {
                                let v = &prepared.vegetation[v_idx];
                                let (eff, phenology_lim) =
                                    resolve_obstacle_transmission(v, sample.resolved.timestamp_ms);
                                if eff >= 1.0 {
                                    continue;
                                }
                                if let Some(lim) = phenology_lim {
                                    collector.record(lim);
                                }
                                att *= eff;
                            }
                            att
                        }
                    }
                };

                if !sample.self_shaded && attenuation >= SUNNY_TRANSMISSION_THRESHOLD {
                    sunny_samples += 1;
                }

                let cs = sample.clear_sky_at(elevation_metres, linke_turbidity)?;
                let poa_direct_wm2 = attenuation * cs.dni_wm2 * sample.cos_pos;
                let poa_diffuse_circumsolar_wm2 = attenuation * cs.dhi_wm2 * cs.ai * sample.rb;
                let poa_diffuse_isotropic_wm2 = cs.dhi_wm2 * (1.0 - cs.ai) * svf_s;
                let poa_diffuse_wm2 = poa_diffuse_circumsolar_wm2 + poa_diffuse_isotropic_wm2;
                let ground_incident_wm2 =
                    attenuation * cs.dni_wm2 * sample.sin_alt + cs.dhi_wm2 * svf_h;
                let poa_reflected_wm2 = DEFAULT_ALBEDO * ground_incident_wm2 * ground_vf;
                let gti_wm2 = poa_direct_wm2 + poa_diffuse_wm2 + poa_reflected_wm2;

                sum_direct_wm2 += poa_direct_wm2;
                sum_global_wm2 += gti_wm2;
            }

            let direct_sun_hours = (sunny_samples as f64) * dt_hours;
            let direct_irradiation_wh_per_m2 = sum_direct_wm2 * dt_hours;
            let global_irradiation_wh_per_m2 = sum_global_wm2 * dt_hours;

            min_direct_sun_hours = min_direct_sun_hours.min(direct_sun_hours);
            max_direct_sun_hours = max_direct_sun_hours.max(direct_sun_hours);
            sum_direct_sun_hours += direct_sun_hours;
            min_global_irradiation_wh_per_m2 =
                min_global_irradiation_wh_per_m2.min(global_irradiation_wh_per_m2);
            max_global_irradiation_wh_per_m2 =
                max_global_irradiation_wh_per_m2.max(global_irradiation_wh_per_m2);

            cells.push(SpatialGridCell {
                col,
                row,
                lon,
                lat,
                direct_sun_hours,
                direct_irradiation_wh_per_m2,
                global_irradiation_wh_per_m2,
                svf_horizontal: svf.svf_horizontal,
                svf_surface: svf.svf_surface,
            });
        }
    }

    let mean_direct_sun_hours = sum_direct_sun_hours / (cells.len() as f64);

    Ok(SpatialGridResult {
        bbox: request.bbox,
        cols: request.cols,
        rows: request.rows,
        interval_minutes: request.interval_minutes,
        sample_count,
        cells,
        min_direct_sun_hours,
        max_direct_sun_hours,
        mean_direct_sun_hours,
        min_global_irradiation_wh_per_m2,
        max_global_irradiation_wh_per_m2,
        limitations: collector.finish(cell_count.saturating_mul(sample_count)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::days_from_civil;
    use opensun_data_model::{
        BuildingObstacle, Footprint, HeightQuality, Position, SceneOrigin, Source,
    };
    use opensun_geometry::{LonLatDeg, Vec2, enu_to_lon_lat};

    fn utc_ms(year: i32, month: u8, day: u8, hour: u8) -> f64 {
        (days_from_civil(year, month, day) as f64) * 86_400_000.0 + f64::from(hour) * 3_600_000.0
    }

    fn rect_at(origin: SceneOrigin, e0: f64, e1: f64, n0: f64, n1: f64) -> Vec<Position> {
        let ll = LonLatDeg {
            lon: origin.lon,
            lat: origin.lat,
        };
        let corners = [(e0, n0), (e1, n0), (e1, n1), (e0, n1)];
        let mut ring: Vec<Position> = corners
            .into_iter()
            .map(|(e, n)| {
                let p = enu_to_lon_lat(ll, Vec2 { e, n });
                vec![p.lon, p.lat]
            })
            .collect();
        ring.push(ring[0].clone());
        ring
    }

    #[test]
    fn building_casts_northern_shadow_wake_in_spatial_grid_and_validates_bounds() {
        let origin = SceneOrigin {
            lon: 11.58,
            lat: 48.14,
        };
        let origin_ll = LonLatDeg {
            lon: origin.lon,
            lat: origin.lat,
        };
        let scene = Scene {
            origin,
            buildings: vec![BuildingObstacle {
                id: "tower".to_string(),
                footprint: Footprint::Polygon(vec![rect_at(origin, -12.0, 12.0, -6.0, 6.0)]),
                base_height: 0.0,
                roof_height: 18.0,
                height_quality: HeightQuality::Surveyed,
                source: Source {
                    provider: "test".to_string(),
                    source_id: "tower".to_string(),
                },
                quality: None,
                height_method: None,
                roof: None,
                conflicts: None,
                merged_from: None,
            }],
            vegetation: Vec::new(),
            terrain: None,
        };

        let sw = enu_to_lon_lat(origin_ll, Vec2 { e: -30.0, n: -30.0 });
        let ne = enu_to_lon_lat(origin_ll, Vec2 { e: 30.0, n: 30.0 });
        let bbox = SpatialGridBBox {
            south: sw.lat,
            west: sw.lon,
            north: ne.lat,
            east: ne.lon,
        };

        // Spring equinox full day at 48.14° N: sun stays in the southern sky all day,
        // so cells south of the tower get full sun while cells immediately north lie in its wake!
        let req = SpatialGridRequest {
            bbox,
            cols: 5,
            rows: 5,
            height_above_ground: 1.5,
            start: utc_ms(2024, 3, 20, 0),
            end: utc_ms(2024, 3, 20, 24),
            interval_minutes: 30.0,
            surface: None,
            linke_turbidity: None,
        };
        let grid = spatial_exposure_grid(&scene, &req, None).expect("spatial grid ok");
        assert_eq!(grid.cells.len(), 25);
        assert_eq!(grid.sample_count, 49);

        // Verify row-major ordering.
        for (idx, cell) in grid.cells.iter().enumerate() {
            assert_eq!(cell.row, idx / 5);
            assert_eq!(cell.col, idx % 5);
        }

        // Center-south cell (col=2, row=0, n ≈ -24 m) is completely unobstructed on direct beam.
        let south_cell = grid.cells[2];
        // Center-north wake cell (col=2, row=3, n ≈ +12 m, 6 m north of 18 m tower) is heavily shaded!
        let north_wake_cell = grid.cells[3 * 5 + 2];

        assert!(
            south_cell.direct_sun_hours > 10.0,
            "expected full sun south of building, got {}",
            south_cell.direct_sun_hours
        );
        assert!(
            north_wake_cell.direct_sun_hours < south_cell.direct_sun_hours * 0.4,
            "expected reduced direct sun hours in northern wake ({} vs {})",
            north_wake_cell.direct_sun_hours,
            south_cell.direct_sun_hours
        );
        assert!(
            north_wake_cell.global_irradiation_wh_per_m2
                < south_cell.global_irradiation_wh_per_m2 * 0.6,
            "expected reduced GTI in northern wake ({} vs {})",
            north_wake_cell.global_irradiation_wh_per_m2,
            south_cell.global_irradiation_wh_per_m2
        );
        // Diffuse sky keeps global irradiation strictly positive even in heavy wake.
        assert!(north_wake_cell.global_irradiation_wh_per_m2 > 200.0);
        assert!(north_wake_cell.svf_horizontal < south_cell.svf_horizontal);

        assert!(grid.min_direct_sun_hours <= north_wake_cell.direct_sun_hours);
        assert!(grid.max_direct_sun_hours >= south_cell.direct_sun_hours);
        assert!(
            grid.mean_direct_sun_hours >= grid.min_direct_sun_hours
                && grid.mean_direct_sun_hours <= grid.max_direct_sun_hours
        );

        // Also test >256 cells fast-dome path (17x17 = 289 cells) and determinism.
        let big_req = SpatialGridRequest {
            cols: 17,
            rows: 17,
            interval_minutes: 60.0,
            ..req
        };
        let big_a = spatial_exposure_grid(&scene, &big_req, None).expect("289-cell grid ok");
        let big_b = spatial_exposure_grid(&scene, &big_req, None).expect("289-cell repeat ok");
        assert_eq!(big_a.cells.len(), 289);
        assert_eq!(big_a, big_b);

        // Reject invalid inputs.
        assert!(
            spatial_exposure_grid(&scene, &SpatialGridRequest { cols: 0, ..req }, None).is_err()
        );
        assert!(
            spatial_exposure_grid(
                &scene,
                &SpatialGridRequest {
                    cols: 65,
                    rows: 65,
                    ..req
                },
                None
            )
            .is_err()
        );
        assert!(
            spatial_exposure_grid(
                &scene,
                &SpatialGridRequest {
                    interval_minutes: 0.0,
                    ..req
                },
                None
            )
            .is_err()
        );
        assert!(
            spatial_exposure_grid(
                &scene,
                &SpatialGridRequest {
                    interval_minutes: 1e-18,
                    ..req
                },
                None
            )
            .is_err()
        );
        assert!(
            spatial_exposure_grid(
                &scene,
                &SpatialGridRequest {
                    end: req.start + 86_400_000.0 * 400.0,
                    interval_minutes: 1.0,
                    ..req
                },
                None
            )
            .is_err()
        );
        assert!(
            spatial_exposure_grid(
                &scene,
                &SpatialGridRequest {
                    start: req.end,
                    end: req.start,
                    ..req
                },
                None
            )
            .is_err()
        );
        assert!(
            spatial_exposure_grid(
                &scene,
                &SpatialGridRequest {
                    bbox: SpatialGridBBox {
                        south: bbox.north,
                        north: bbox.south,
                        ..bbox
                    },
                    ..req
                },
                None
            )
            .is_err()
        );
    }
}
