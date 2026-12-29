//! Curvature- and refraction-aware deterministic terrain horizon marching.

use crate::grid::{ElevationGrid, TileSampler};
use opensun_data_model::{Failure, OpenSunResult};
use opensun_geometry::{LonLatDeg, Vec2, enu_to_lon_lat};
use serde::{Deserialize, Serialize};
use std::f64::consts::FRAC_PI_2;

/// Mean Earth radius, metres (IUGG R1).
pub const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// Standard atmospheric refraction coefficient for geodetic levelling.
pub const DEFAULT_REFRACTION_COEFFICIENT: f64 = 0.13;

/// Default terrain march step in metres.
pub const DEFAULT_STEP_METRES: f64 = 30.0;

/// Default maximum terrain march distance in metres.
pub const DEFAULT_MAX_DISTANCE_METRES: f64 = 20_000.0;

/// How far a point at horizontal distance `distance_metres` falls below the observer's
/// tangent plane: `(1 - k) * d^2 / (2R)`.
pub fn curvature_drop(distance_metres: f64, refraction_coefficient: f64) -> f64 {
    ((1.0 - refraction_coefficient) * distance_metres * distance_metres) / (2.0 * EARTH_RADIUS_M)
}

fn default_max_distance_metres() -> f64 {
    DEFAULT_MAX_DISTANCE_METRES
}

fn default_step_metres() -> f64 {
    DEFAULT_STEP_METRES
}

fn default_apply_curvature() -> bool {
    true
}

fn default_refraction_coefficient() -> f64 {
    DEFAULT_REFRACTION_COEFFICIENT
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HorizonMarchOptions {
    /// Observer longitude, WGS84 degrees.
    pub lon: f64,
    /// Observer latitude, WGS84 degrees.
    pub lat: f64,
    /// Eye height above the ground surface, metres.
    pub height_above_ground: f64,
    /// Direction to look, radians clockwise from north (`0 = N`, `pi/2 = E`).
    pub azimuth_rad: f64,
    /// Maximum march distance in metres (default `20_000.0`).
    #[serde(default = "default_max_distance_metres")]
    pub max_distance_metres: f64,
    /// March step in metres (default `30.0`).
    #[serde(default = "default_step_metres")]
    pub step_metres: f64,
    /// Earth curvature + refraction correction (default `true`).
    #[serde(default = "default_apply_curvature")]
    pub apply_curvature: bool,
    /// Atmospheric refraction coefficient (default `0.13`). Ignored when `apply_curvature` is `false`.
    #[serde(default = "default_refraction_coefficient")]
    pub refraction_coefficient: f64,
}

impl HorizonMarchOptions {
    pub fn new(lon: f64, lat: f64, height_above_ground: f64, azimuth_rad: f64) -> Self {
        Self {
            lon,
            lat,
            height_above_ground,
            azimuth_rad,
            ..Self::default()
        }
    }
}

impl Default for HorizonMarchOptions {
    fn default() -> Self {
        Self {
            lon: 0.0,
            lat: 0.0,
            height_above_ground: 0.0,
            azimuth_rad: 0.0,
            max_distance_metres: DEFAULT_MAX_DISTANCE_METRES,
            step_metres: DEFAULT_STEP_METRES,
            apply_curvature: true,
            refraction_coefficient: DEFAULT_REFRACTION_COEFFICIENT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerrainHorizon {
    /// Apparent altitude of the highest terrain in this azimuth, radians above horizontal.
    /// Negative when all terrain is below the observer.
    pub horizon_altitude_rad: f64,
    /// Horizontal distance to the sample that set the horizon, metres.
    pub horizon_distance_metres: f64,
    /// Observer eye elevation above the DEM datum, metres.
    pub observer_elevation_metres: f64,
    /// Sampling parameters actually used.
    pub step_metres: f64,
    pub max_distance_metres: f64,
    pub sample_count: usize,
    pub apply_curvature: bool,
    pub refraction_coefficient: f64,
    /// Present when the march stopped short of `max_distance_metres` because it walked off
    /// DEM coverage (a hole or the edge of the loaded grid).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncation: Option<Failure>,
}

/// March the terrain outward from the observer along one azimuth and return the terrain horizon.
///
/// Deterministic: samples run at `d = step, 2*step, ... <= max_distance`, in order,
/// with no clock and no randomness. Walking off DEM coverage stops the march and records
/// `truncation`; a malformed grid propagates as `Err(Failure::MalformedInput { .. })`.
pub fn march_terrain_horizon(
    grid: &ElevationGrid,
    options: &HorizonMarchOptions,
) -> OpenSunResult<TerrainHorizon> {
    let step_metres = options.step_metres;
    let max_distance_metres = options.max_distance_metres;
    let apply_curvature = options.apply_curvature;
    let refraction_coefficient = options.refraction_coefficient;

    if !step_metres.is_finite()
        || !max_distance_metres.is_finite()
        || step_metres <= 0.0
        || max_distance_metres <= 0.0
    {
        return Err(Failure::malformed(format!(
            "stepMetres and maxDistanceMetres must be > 0, got {step_metres} and {max_distance_metres}"
        )));
    }

    if grid.tile_size == 0 {
        return Err(Failure::malformed("grid tileSize must be > 0"));
    }
    if !options.lon.is_finite() || !options.lat.is_finite() {
        return Err(Failure::malformed("sample coordinates must be finite"));
    }
    let mut sampler = TileSampler::new(grid)?;
    let ground = sampler.sample(options.lon, options.lat)?;
    let eye = ground + options.height_above_ground;

    let origin = LonLatDeg {
        lon: options.lon,
        lat: options.lat,
    };
    let sin_az = options.azimuth_rad.sin();
    let cos_az = options.azimuth_rad.cos();

    let mut horizon_altitude_rad = -FRAC_PI_2;
    let mut horizon_distance_metres = 0.0;
    let mut sample_count: usize = 0;

    // Integer index, not an accumulator: d lands on step, 2*step, ... without drift.
    let mut i: usize = 1;
    while (i as f64) * step_metres <= max_distance_metres {
        let d = (i as f64) * step_metres;
        let p = enu_to_lon_lat(
            origin,
            Vec2 {
                e: sin_az * d,
                n: cos_az * d,
            },
        );
        match sampler.sample(p.lon, p.lat) {
            Ok(h) => {
                sample_count += 1;
                let drop = if apply_curvature {
                    curvature_drop(d, refraction_coefficient)
                } else {
                    0.0
                };
                let alt = (h - drop - eye).atan2(d);
                if alt > horizon_altitude_rad {
                    horizon_altitude_rad = alt;
                    horizon_distance_metres = d;
                }
            }
            Err(err) => {
                if !matches!(err, Failure::DataLimitation { .. }) {
                    return Err(err);
                }
                let marched_metres = ((i - 1) as f64) * step_metres;
                let detail = format!(
                    "terrain horizon march truncated at {marched_metres} m of {max_distance_metres} m requested ({})",
                    err.detail()
                );
                return Ok(TerrainHorizon {
                    horizon_altitude_rad,
                    horizon_distance_metres,
                    observer_elevation_metres: eye,
                    step_metres,
                    max_distance_metres,
                    sample_count,
                    apply_curvature,
                    refraction_coefficient,
                    truncation: Some(Failure::DataLimitation {
                        detail,
                        marched_metres: Some(marched_metres),
                        max_distance_metres: Some(max_distance_metres),
                    }),
                });
            }
        }
        i += 1;
    }

    if sample_count == 0 {
        return Err(Failure::malformed(format!(
            "stepMetres {step_metres} exceeds maxDistanceMetres {max_distance_metres}"
        )));
    }

    Ok(TerrainHorizon {
        horizon_altitude_rad,
        horizon_distance_metres,
        observer_elevation_metres: eye,
        step_metres,
        max_distance_metres,
        sample_count,
        apply_curvature,
        refraction_coefficient,
        truncation: None,
    })
}

/// True when terrain hides a sun at `sun_altitude_rad` (radians above horizontal).
pub fn is_sun_blocked_by_terrain(horizon: &TerrainHorizon, sun_altitude_rad: f64) -> bool {
    sun_altitude_rad <= horizon.horizon_altitude_rad
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dem::DemTile;
    use crate::grid::tile_key;
    use crate::tile::{Tile, lon_lat_to_tile, tile_pixel_to_lon_lat};
    use opensun_geometry::lon_lat_to_enu;
    use std::collections::BTreeMap;
    use std::f64::consts::PI;

    const Z: u32 = 14;
    const SIZE: u32 = 8;
    const DEG: f64 = PI / 180.0;
    const EAST: f64 = FRAC_PI_2;

    fn home_tile() -> Tile {
        lon_lat_to_tile(13.377_704, 52.516_275, Z)
    }

    fn observer_point() -> LonLatDeg {
        tile_pixel_to_lon_lat(home_tile(), 0, 4, SIZE)
    }

    /// Grid whose elevation depends only on the eastward offset from the observer.
    fn eastward_grid(height_at_east: impl Fn(f64) -> f64) -> ElevationGrid {
        let home = home_tile();
        let observer = observer_point();
        let mut tiles = BTreeMap::new();
        for tx in (home.x - 1)..=(home.x + 4) {
            for ty in (home.y - 1)..=(home.y + 1) {
                let mut heights = vec![0.0_f32; (SIZE * SIZE) as usize];
                for py in 0..SIZE {
                    for px in 0..SIZE {
                        let p = tile_pixel_to_lon_lat(Tile { z: Z, x: tx, y: ty }, px, py, SIZE);
                        heights[(py * SIZE + px) as usize] =
                            height_at_east(lon_lat_to_enu(observer, p).e) as f32;
                    }
                }
                tiles.insert(
                    tile_key(tx, ty),
                    DemTile {
                        width: SIZE,
                        height: SIZE,
                        heights,
                    },
                );
            }
        }
        ElevationGrid {
            zoom: Z,
            tile_size: SIZE,
            tiles,
        }
    }

    fn assert_close(actual: f64, expected: f64, decimals: i32) {
        let tol = 0.5 * 10.0_f64.powi(-decimals);
        assert!(
            (actual - expected).abs() < tol,
            "expected {actual} to be within {tol} of {expected}"
        );
    }

    #[test]
    fn curvature_drop_matches_formula_at_1_10_and_50_km() {
        for d in [1_000.0, 10_000.0, 50_000.0] {
            assert_close(
                curvature_drop(d, DEFAULT_REFRACTION_COEFFICIENT),
                ((1.0 - DEFAULT_REFRACTION_COEFFICIENT) * d * d) / (2.0 * EARTH_RADIUS_M),
                12,
            );
        }
    }

    #[test]
    fn curvature_drop_has_documented_magnitudes() {
        assert_close(
            curvature_drop(1_000.0, DEFAULT_REFRACTION_COEFFICIENT),
            0.0683,
            4,
        );
        assert_close(
            curvature_drop(10_000.0, DEFAULT_REFRACTION_COEFFICIENT),
            6.828,
            3,
        );
        assert_close(
            curvature_drop(50_000.0, DEFAULT_REFRACTION_COEFFICIENT),
            170.7,
            1,
        );
        // Uncorrected geometric drop, k = 0.
        assert_close(curvature_drop(10_000.0, 0.0), 7.848, 3);
        assert_close(curvature_drop(50_000.0, 0.0), 196.2, 1);
    }

    #[test]
    fn recovers_exact_slope_angle_of_linear_ramp() {
        let observer = observer_point();
        let grid = eastward_grid(|e| if e > 0.0 { (5.0 * DEG).tan() * e } else { 0.0 });
        let r = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 0.0,
                azimuth_rad: EAST,
                max_distance_metres: 2_000.0,
                step_metres: 50.0,
                apply_curvature: false,
                ..HorizonMarchOptions::default()
            },
        )
        .expect("march succeeded");
        assert_close(r.horizon_altitude_rad / DEG, 5.0, 3);
        assert!(is_sun_blocked_by_terrain(&r, 4.0 * DEG));
        assert!(!is_sun_blocked_by_terrain(&r, 6.0 * DEG));
    }

    #[test]
    fn reports_sampling_parameters_it_used() {
        let observer = observer_point();
        let grid = eastward_grid(|_| 0.0);
        let r = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 2.0,
                azimuth_rad: EAST,
                max_distance_metres: 1_000.0,
                step_metres: 25.0,
                ..HorizonMarchOptions::default()
            },
        )
        .expect("march succeeded");
        assert_eq!(r.step_metres, 25.0);
        assert_eq!(r.max_distance_metres, 1_000.0);
        assert_eq!(r.sample_count, 40);
        assert!(r.apply_curvature);
        assert_eq!(r.refraction_coefficient, DEFAULT_REFRACTION_COEFFICIENT);
        assert_close(r.observer_elevation_metres, 2.0, 6);
        assert!(r.horizon_altitude_rad < 0.0);
    }

    #[test]
    fn ridge_at_1km_blocks_low_sun_and_lets_higher_one_through() {
        let observer = observer_point();
        let grid = eastward_grid(|e| {
            if (900.0..=1_100.0).contains(&e) {
                100.0
            } else {
                0.0
            }
        });
        let r = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 0.0,
                azimuth_rad: EAST,
                max_distance_metres: 3_000.0,
                step_metres: 25.0,
                apply_curvature: false,
                ..HorizonMarchOptions::default()
            },
        )
        .expect("march succeeded");
        let lower = 100.0_f64.atan2(1_100.0);
        let upper = 100.0_f64.atan2(900.0);
        assert!(r.horizon_altitude_rad > lower);
        assert!(r.horizon_altitude_rad < upper);
        assert!(r.horizon_distance_metres > 800.0);
        assert!(r.horizon_distance_metres < 1_200.0);
        assert!(is_sun_blocked_by_terrain(&r, lower - 0.5 * DEG));
        assert!(!is_sun_blocked_by_terrain(&r, upper + 1.0 * DEG));
    }

    #[test]
    fn curvature_lowers_distant_horizon_by_documented_drop() {
        let observer = observer_point();
        let grid = eastward_grid(|e| if e >= 4_000.0 { 100.0 } else { 0.0 });
        let base = HorizonMarchOptions {
            lon: observer.lon,
            lat: observer.lat,
            height_above_ground: 0.0,
            azimuth_rad: EAST,
            max_distance_metres: 6_000.0,
            step_metres: 100.0,
            ..HorizonMarchOptions::default()
        };
        let flat = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                apply_curvature: false,
                ..base
            },
        )
        .expect("flat march");
        let curved = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                apply_curvature: true,
                ..base
            },
        )
        .expect("curved march");
        assert!(curved.horizon_altitude_rad < flat.horizon_altitude_rad);
        let d = curved.horizon_distance_metres;
        assert_eq!(flat.horizon_distance_metres, d);
        let drop = (flat.horizon_altitude_rad.tan() - curved.horizon_altitude_rad.tan()) * d;
        assert_close(drop, curvature_drop(d, DEFAULT_REFRACTION_COEFFICIENT), 6);
    }

    #[test]
    fn stops_at_dem_hole_along_ray_and_reports_truncation_not_error() {
        let home = home_tile();
        let observer = observer_point();
        let mut holed = eastward_grid(|_| 0.0);
        holed.tiles.remove(&tile_key(home.x + 1, home.y));

        let r = march_terrain_horizon(
            &holed,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 1.5,
                azimuth_rad: EAST,
                max_distance_metres: 3_000.0,
                step_metres: 50.0,
                ..HorizonMarchOptions::default()
            },
        )
        .expect("truncated march returns Ok");

        let trunc = r.truncation.as_ref().expect("truncation present");
        assert_eq!(trunc.kind_str(), "data-limitation");
        assert!(trunc.detail().contains("3000 m requested"));
        assert!((r.sample_count as f64) * r.step_metres < 3_000.0);
        match trunc {
            Failure::DataLimitation {
                marched_metres,
                max_distance_metres,
                ..
            } => {
                assert_eq!(
                    *marched_metres,
                    Some((r.sample_count as f64) * r.step_metres)
                );
                assert_eq!(*max_distance_metres, Some(3_000.0));
            }
            other => panic!("expected DataLimitation, got {other:?}"),
        }
    }

    #[test]
    fn does_not_truncate_when_march_stays_fully_inside_coverage() {
        let observer = observer_point();
        let grid = eastward_grid(|_| 0.0);
        let r = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 1.5,
                azimuth_rad: EAST,
                max_distance_metres: 500.0,
                step_metres: 50.0,
                ..HorizonMarchOptions::default()
            },
        )
        .expect("march succeeded");
        assert!(r.truncation.is_none());
        assert_eq!(r.sample_count, 10);
    }

    #[test]
    fn still_errs_on_genuinely_malformed_tile_size_mismatch() {
        let home = home_tile();
        let observer = observer_point();
        let mut malformed = eastward_grid(|_| 0.0);
        let key = tile_key(home.x + 1, home.y);
        let bad_tile = malformed.tiles.get_mut(&key).expect("tile exists");
        bad_tile.width = SIZE + 1;

        let err = march_terrain_horizon(
            &malformed,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 1.5,
                azimuth_rad: EAST,
                max_distance_metres: 3_000.0,
                step_metres: 50.0,
                ..HorizonMarchOptions::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.kind_str(), "malformed-input");
    }

    #[test]
    fn is_deterministic_for_identical_inputs() {
        let observer = observer_point();
        let grid = eastward_grid(|e| (e / 300.0).sin() * 40.0);
        let opts = HorizonMarchOptions {
            lon: observer.lon,
            lat: observer.lat,
            height_above_ground: 1.7,
            azimuth_rad: EAST,
            max_distance_metres: 2_000.0,
            step_metres: 30.0,
            ..HorizonMarchOptions::default()
        };
        assert_eq!(
            march_terrain_horizon(&grid, &opts),
            march_terrain_horizon(&grid, &opts)
        );
    }

    #[test]
    fn samples_exact_multiples_of_step_even_when_step_does_not_divide_evenly_in_binary() {
        let observer = observer_point();
        let grid = eastward_grid(|_| 0.0);
        let r = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 0.0,
                azimuth_rad: EAST,
                max_distance_metres: 3_000.0,
                step_metres: 0.3,
                ..HorizonMarchOptions::default()
            },
        )
        .expect("march succeeded");
        assert_eq!(r.sample_count, 10_000);
    }

    #[test]
    fn does_not_see_terrain_closer_than_one_step() {
        let observer = observer_point();
        let grid = eastward_grid(|e| {
            if (5.0..=20.0).contains(&e) {
                100.0
            } else {
                0.0
            }
        });
        let r = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 1.5,
                azimuth_rad: EAST,
                max_distance_metres: 500.0,
                step_metres: 30.0,
                apply_curvature: false,
                ..HorizonMarchOptions::default()
            },
        )
        .expect("march succeeded");
        assert!(r.horizon_altitude_rad < 0.0);
        assert_eq!(r.step_metres, 30.0);
    }

    #[test]
    fn rejects_non_positive_step_or_step_exceeding_max_distance() {
        let observer = observer_point();
        let grid = eastward_grid(|_| 0.0);
        let err = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 0.0,
                azimuth_rad: EAST,
                step_metres: 0.0,
                ..HorizonMarchOptions::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.kind_str(), "malformed-input");

        let err2 = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 0.0,
                azimuth_rad: EAST,
                step_metres: 100.0,
                max_distance_metres: 50.0,
                ..HorizonMarchOptions::default()
            },
        )
        .unwrap_err();
        assert_eq!(err2.kind_str(), "malformed-input");

        let err_nan = march_terrain_horizon(
            &grid,
            &HorizonMarchOptions {
                lon: observer.lon,
                lat: observer.lat,
                height_above_ground: 0.0,
                azimuth_rad: EAST,
                step_metres: f64::NAN,
                ..HorizonMarchOptions::default()
            },
        )
        .unwrap_err();
        assert_eq!(err_nan.kind_str(), "malformed-input");
    }
}
