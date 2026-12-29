//! Temporal direct-sun exposure and clear-sky direct POA irradiation over an arbitrary time window.

use crate::scene::{Observer, PreparedScene, TerrainInput, prepare_scene, validate_observer};
use crate::svf::{SkyViewOptions, sky_view_with_prepared};
use crate::visibility::{
    PointVisibility, When, observer_position_and_ground, resolve_sun_at_coords,
    visibility_sample_only,
};
use opensun_data_model::{Failure, OpenSunResult, Scene};
use opensun_solar::{
    MAX_TEMPORAL_SAMPLES, MIN_TEMPORAL_INTERVAL_MINUTES, PvSpec, pv_yield_kwh_from_irradiation_wh,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Closed UTC epoch-millisecond interval `[start, end]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interval {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExposureRequest {
    pub observer: Observer,
    /// Window start, UTC epoch milliseconds (inclusive).
    pub start: f64,
    /// Window end, UTC epoch milliseconds (inclusive).
    pub end: f64,
    /// Sampling interval in minutes (`> 0`).
    pub interval_minutes: f64,
    /// Instant for `sunny_now` and next transitions; defaults to `start`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Exposure {
    pub sunny_now: bool,
    pub next_sun_transition: Option<f64>,
    pub next_shade_transition: Option<f64>,
    pub sunny_intervals: Vec<Interval>,
    pub direct_sun_hours: f64,
    pub direct_irradiation_wh_per_m2: f64,
    pub peak_direct_irradiance_wm2: f64,
    pub sky_view_factor: f64,
    pub surface_sky_view_factor: f64,
    pub diffuse_irradiation_wh_per_m2: f64,
    pub reflected_irradiation_wh_per_m2: f64,
    pub global_irradiation_wh_per_m2: f64,
    pub peak_gti_wm2: f64,
    pub specific_pv_yield_kwh_per_kwp: f64,
    pub interval_minutes: f64,
    pub sample_count: usize,
    pub below_horizon_samples: usize,
    pub window: Interval,
    pub limitations: Vec<Failure>,
}

/// Deterministic limitation deduplicator that collapses per-azimuth terrain horizon truncations
/// into a single summary [`Failure::DataLimitation`].
#[derive(Debug, Default)]
pub(crate) struct LimitationCollector {
    items: BTreeMap<(&'static str, String), Failure>,
    terrain_truncation: Option<(f64, f64, usize)>,
}

impl LimitationCollector {
    pub fn record(&mut self, f: Failure) {
        self.record_with_grid_flag(f, true);
    }

    pub fn record_with_grid_flag(&mut self, f: Failure, is_grid_sample: bool) {
        if let Failure::DataLimitation {
            marched_metres: Some(marched),
            max_distance_metres: Some(max_dist),
            ..
        } = &f
        {
            let marched = *marched;
            let max_dist = *max_dist;
            let delta = usize::from(is_grid_sample);
            self.terrain_truncation = Some(match self.terrain_truncation {
                None => (marched, max_dist, delta),
                Some((prev_min, prev_max, count)) => {
                    (prev_min.min(marched), prev_max, count + delta)
                }
            });
            return;
        }
        self.items.insert((f.kind_str(), f.detail().to_string()), f);
    }

    pub fn record_all(&mut self, failures: impl IntoIterator<Item = Failure>) {
        for f in failures {
            self.record_with_grid_flag(f, true);
        }
    }

    pub fn record_instant_all(&mut self, failures: impl IntoIterator<Item = Failure>) {
        for f in failures {
            self.record_with_grid_flag(f, false);
        }
    }

    pub fn finish(mut self, sample_count: usize) -> Vec<Failure> {
        if let Some((marched_metres, max_distance_metres, count)) = self.terrain_truncation {
            let detail = if count > 0 {
                format!(
                    "terrain horizon march truncated as close as {} m of {} m requested at {} of {} samples (DEM coverage edge)",
                    marched_metres.round() as i64,
                    max_distance_metres.round() as i64,
                    count,
                    sample_count,
                )
            } else {
                format!(
                    "terrain horizon march truncated at {} m of {} m requested at queried instant (DEM coverage edge)",
                    marched_metres.round() as i64,
                    max_distance_metres.round() as i64,
                )
            };
            let collapsed = Failure::DataLimitation {
                detail: detail.clone(),
                marched_metres: Some(marched_metres),
                max_distance_metres: Some(max_distance_metres),
            };
            self.items.insert(("data-limitation", detail), collapsed);
        }
        self.items.into_values().collect()
    }
}

/// Evaluate direct-sun exposure and clear-sky direct POA irradiation at `request.observer`
/// across `[request.start, request.end]` using the midpoint rule.
pub fn point_exposure(
    scene: &Scene,
    request: &ExposureRequest,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<Exposure> {
    point_exposure_in_window(scene, request, None, terrain)
}

/// Evaluate direct-sun exposure across sample points `[request.start, request.end]`, reporting
/// `window_override` (when given) as the logical enclosing window (e.g. a 24 h solar day whose
/// sample midpoints lie at `day.start + half ..= day.end - half`).
pub fn point_exposure_in_window(
    scene: &Scene,
    request: &ExposureRequest,
    window_override: Option<Interval>,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<Exposure> {
    Ok(point_visibility_and_exposure_in_window(scene, request, window_override, terrain)?.1)
}

/// Evaluate both instantaneous [`PointVisibility`] at `request.now` (defaulting to `request.start`)
/// and full-window [`Exposure`] in one pass, sharing a single scene preparation, sky-view-factor
/// evaluation, and instantaneous visibility sample.
pub fn point_visibility_and_exposure_in_window(
    scene: &Scene,
    request: &ExposureRequest,
    window_override: Option<Interval>,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<(PointVisibility, Exposure)> {
    validate_observer(&request.observer)?;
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
    let now = request.now.unwrap_or(request.start);
    if !now.is_finite() {
        return Err(Failure::malformed(format!(
            "now must be finite UTC epoch milliseconds, got {now}"
        )));
    }

    let prepared = prepare_scene(scene, terrain)?;
    let (origin, ground_m) = observer_position_and_ground(scene, &request.observer, terrain)?;
    let svf = sky_view_with_prepared(
        &prepared,
        origin,
        &request.observer,
        Some(now),
        SkyViewOptions::default(),
        terrain,
    )?;
    let svf_pair = (svf.svf_horizontal, svf.svf_surface);

    let half = step_ms / 2.0;
    let dt_hours = request.interval_minutes / 60.0;

    let mut collector = LimitationCollector::default();
    collector.record_all(prepared.limitations.iter().cloned());

    let mut sunny_intervals = Vec::new();
    let mut sample_count: usize = 0;
    let mut below_horizon_samples: usize = 0;
    let mut sunny_samples: usize = 0;
    let mut sum_irradiance_wm2 = 0.0;
    let mut sum_diffuse_wm2 = 0.0;
    let mut sum_reflected_wm2 = 0.0;
    let mut sum_gti_wm2 = 0.0;
    let mut peak_direct_irradiance_wm2 = 0.0_f64;
    let mut peak_gti_wm2 = 0.0_f64;
    let mut run_start: Option<f64> = None;
    let mut previous = 0.0;

    for k in 0..=MAX_TEMPORAL_SAMPLES {
        let t = request.start + ((k as f64) * step_ms).round();
        if t > request.end {
            break;
        }
        sample_count += 1;
        let resolved = resolve_sun_at_coords(
            request.observer.lon,
            request.observer.lat,
            When::Timestamp(t),
        )?;
        if resolved.sun.altitude_rad <= 0.0 {
            below_horizon_samples += 1;
        }
        let v = visibility_sample_only(
            &prepared,
            origin,
            ground_m,
            &request.observer,
            resolved,
            svf_pair,
            terrain,
        )?;
        collector.record_all(v.limitations);
        sum_irradiance_wm2 += v.direct_irradiance_wm2;
        sum_diffuse_wm2 += v.diffuse_irradiance_wm2;
        sum_reflected_wm2 += v.reflected_irradiance_wm2;
        sum_gti_wm2 += v.gti_wm2;
        peak_direct_irradiance_wm2 = peak_direct_irradiance_wm2.max(v.direct_irradiance_wm2);
        peak_gti_wm2 = peak_gti_wm2.max(v.gti_wm2);

        if v.sunny {
            sunny_samples += 1;
            if run_start.is_none() {
                run_start = Some(t - half);
            }
            previous = t;
        } else if let Some(rs) = run_start.take() {
            sunny_intervals.push(Interval {
                start: rs,
                end: previous + half,
            });
        }
    }
    if let Some(rs) = run_start {
        sunny_intervals.push(Interval {
            start: rs,
            end: previous + half,
        });
    }
    if let Some(win) = window_override {
        for iv in &mut sunny_intervals {
            if (iv.start - win.start).abs() < 1e-2 {
                iv.start = win.start;
            }
            if (iv.end - win.end).abs() < 1e-2 {
                iv.end = win.end;
            }
        }
    }

    let now_resolved = resolve_sun_at_coords(
        request.observer.lon,
        request.observer.lat,
        When::Timestamp(now),
    )?;
    let mut now_visibility = visibility_sample_only(
        &prepared,
        origin,
        ground_m,
        &request.observer,
        now_resolved,
        svf_pair,
        terrain,
    )?;
    collector.record_instant_all(now_visibility.limitations.iter().cloned());
    let mut full_now_limitations = prepared.limitations.clone();
    full_now_limitations.extend(now_visibility.limitations);
    now_visibility.limitations = full_now_limitations;

    let next_sun_transition = sunny_intervals.iter().map(|i| i.start).find(|&t| t > now);
    let next_shade_transition = sunny_intervals.iter().map(|i| i.end).find(|&t| t > now);

    let direct_irradiation_wh_per_m2 = sum_irradiance_wm2 * dt_hours;
    let diffuse_irradiation_wh_per_m2 = sum_diffuse_wm2 * dt_hours;
    let reflected_irradiation_wh_per_m2 = sum_reflected_wm2 * dt_hours;
    let global_irradiation_wh_per_m2 = sum_gti_wm2 * dt_hours;
    let specific_pv_yield_kwh_per_kwp =
        pv_yield_kwh_from_irradiation_wh(global_irradiation_wh_per_m2, PvSpec::default())
            .map_err(Failure::malformed)?;

    let exposure = Exposure {
        sunny_now: now_visibility.sunny,
        next_sun_transition,
        next_shade_transition,
        sunny_intervals,
        direct_sun_hours: (sunny_samples as f64) * dt_hours,
        direct_irradiation_wh_per_m2,
        peak_direct_irradiance_wm2,
        sky_view_factor: svf.svf_horizontal,
        surface_sky_view_factor: svf.svf_surface,
        diffuse_irradiation_wh_per_m2,
        reflected_irradiation_wh_per_m2,
        global_irradiation_wh_per_m2,
        peak_gti_wm2,
        specific_pv_yield_kwh_per_kwp,
        interval_minutes: request.interval_minutes,
        sample_count,
        below_horizon_samples,
        window: window_override.unwrap_or(Interval {
            start: request.start,
            end: request.end,
        }),
        limitations: collector.finish(sample_count),
    };

    Ok((now_visibility, exposure))
}

/// Fast interactive time-slider update within an already-evaluated solar-day window:
/// evaluates instantaneous [`PointVisibility`] at `now_ms` against `prepared` and updates
/// `sunny_now`, `next_sun_transition`, and `next_shade_transition` on `base_exposure` without
/// re-running the 288-sample daily integral or 324-ray SVF when phenology has not changed.
pub fn update_exposure_instant(
    scene: &Scene,
    prepared: &PreparedScene,
    base_exposure: &Exposure,
    observer: &Observer,
    now_ms: f64,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<(PointVisibility, Exposure)> {
    validate_observer(observer)?;
    if !now_ms.is_finite() {
        return Err(Failure::malformed(format!(
            "now must be finite UTC epoch milliseconds, got {now_ms}"
        )));
    }
    let (origin, ground_m) = observer_position_and_ground(scene, observer, terrain)?;
    let svf_pair = (
        base_exposure.sky_view_factor,
        base_exposure.surface_sky_view_factor,
    );
    let now_resolved = resolve_sun_at_coords(observer.lon, observer.lat, When::Timestamp(now_ms))?;
    let mut vis = visibility_sample_only(
        prepared,
        origin,
        ground_m,
        observer,
        now_resolved,
        svf_pair,
        terrain,
    )?;
    let mut full_lims = prepared.limitations.clone();
    full_lims.extend(vis.limitations.iter().cloned());

    let mut updated = base_exposure.clone();
    updated.sunny_now = vis.sunny;
    updated.next_sun_transition = updated
        .sunny_intervals
        .iter()
        .map(|i| i.start)
        .find(|&t| t > now_ms);
    updated.next_shade_transition = updated
        .sunny_intervals
        .iter()
        .map(|i| i.end)
        .find(|&t| t > now_ms);
    for lim in &vis.limitations {
        if !updated.limitations.contains(lim) {
            updated.limitations.push(lim.clone());
        }
    }
    vis.limitations = full_lims;
    Ok((vis, updated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::days_from_civil;
    use opensun_data_model::SceneOrigin;
    use opensun_solar::SurfaceOrientation;
    use opensun_terrain::{
        DemTile, ElevationGrid, lon_lat_to_tile, tile_key, tile_pixel_to_lon_lat,
    };
    use std::f64::consts::{FRAC_PI_2, PI};

    fn utc_ms(year: i32, month: u8, day: u8, hour: u8) -> f64 {
        (days_from_civil(year, month, day) as f64) * 86_400_000.0 + f64::from(hour) * 3_600_000.0
    }

    fn single_tile_fixture() -> (Scene, TerrainInput, SceneOrigin) {
        const ZOOM: u32 = 14;
        const TILE_SIZE: u32 = 8;
        let home = lon_lat_to_tile(13.377_704, 52.516_275, ZOOM);
        let origin_ll = tile_pixel_to_lon_lat(home, 4, 4, TILE_SIZE);
        let origin = SceneOrigin {
            lon: origin_ll.lon,
            lat: origin_ll.lat,
        };
        let mut tiles = BTreeMap::new();
        tiles.insert(
            tile_key(home.x, home.y),
            DemTile {
                width: TILE_SIZE,
                height: TILE_SIZE,
                heights: vec![500.0; (TILE_SIZE * TILE_SIZE) as usize],
            },
        );
        let grid = ElevationGrid {
            zoom: ZOOM,
            tile_size: TILE_SIZE,
            tiles,
        };
        let scene = Scene {
            origin,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        (scene, TerrainInput::new(grid), origin)
    }

    #[test]
    fn surfaces_and_collapses_per_sample_terrain_truncations() {
        let (flat_scene, terrain, origin) = single_tile_fixture();
        let day_start = utc_ms(2024, 3, 20, 0);
        let day_end = day_start + 24.0 * 3_600_000.0;
        let request = ExposureRequest {
            observer: Observer::ground(origin.lon, origin.lat, 1.6),
            start: day_start,
            end: day_end,
            interval_minutes: 30.0,
            now: Some(day_start),
        };

        let r = point_exposure(&flat_scene, &request, Some(&terrain)).expect("exposure ok");
        assert!(!r.sunny_now);

        let truncations: Vec<_> = r
            .limitations
            .iter()
            .filter(|f| {
                matches!(
                    f,
                    Failure::DataLimitation {
                        marched_metres: Some(_),
                        ..
                    }
                )
            })
            .collect();
        assert_eq!(truncations.len(), 1);
        match truncations[0] {
            Failure::DataLimitation {
                detail,
                marched_metres,
                max_distance_metres,
            } => {
                assert!(marched_metres.unwrap() >= 0.0);
                assert_eq!(*max_distance_metres, Some(20_000.0));
                assert!(detail.contains("of 20000 m requested"));
                assert!(detail.ends_with("(DEM coverage edge)"));
                // Extract `at X of Y samples` and confirm X > 1.
                let after_at = detail.split("requested at ").nth(1).unwrap();
                let count_str = after_at.split(" of ").next().unwrap();
                let count: usize = count_str.parse().unwrap();
                assert!(count > 1);
            }
            other => panic!("expected DataLimitation, got {other:?}"),
        }

        // Deterministic across repeated calls.
        let r2 = point_exposure(&flat_scene, &request, Some(&terrain)).expect("exposure ok");
        assert_eq!(r.limitations, r2.limitations);
    }

    #[test]
    fn ref06_polar_day_and_polar_night_and_poa_irradiation() {
        let origin = SceneOrigin {
            lon: 18.96,
            lat: 69.65,
        };
        let scene = Scene {
            origin,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let observer = Observer::ground(origin.lon, origin.lat, 0.0);

        // Summer solstice polar day: 24 hourly samples 00:00..23:00 UTC -> 24.0 h.
        let summer = point_exposure(
            &scene,
            &ExposureRequest {
                observer,
                start: utc_ms(2024, 6, 21, 0),
                end: utc_ms(2024, 6, 21, 23),
                interval_minutes: 60.0,
                now: Some(utc_ms(2024, 6, 21, 12)),
            },
            None,
        )
        .expect("summer polar day ok");
        assert_eq!(summer.sample_count, 24);
        assert_eq!(summer.below_horizon_samples, 0);
        assert_eq!(summer.direct_sun_hours, 24.0);
        assert_eq!(summer.sunny_intervals.len(), 1);
        assert!(summer.sunny_now);
        assert!(summer.direct_irradiation_wh_per_m2 > 4_000.0);
        assert!(summer.peak_direct_irradiance_wm2 > 400.0);

        // Winter solstice polar night: 24 hourly samples -> 0.0 h, 0 Wh/m².
        let winter = point_exposure(
            &scene,
            &ExposureRequest {
                observer,
                start: utc_ms(2024, 12, 21, 0),
                end: utc_ms(2024, 12, 21, 23),
                interval_minutes: 60.0,
                now: None,
            },
            None,
        )
        .expect("winter polar night ok");
        assert_eq!(winter.sample_count, 24);
        assert_eq!(winter.below_horizon_samples, 24);
        assert_eq!(winter.direct_sun_hours, 0.0);
        assert_eq!(winter.direct_irradiation_wh_per_m2, 0.0);
        assert_eq!(winter.peak_direct_irradiance_wm2, 0.0);
        assert!(winter.sunny_intervals.is_empty());
    }

    #[test]
    fn south_vs_north_vertical_facade_daily_irradiation_at_mid_latitude() {
        let origin = SceneOrigin {
            lon: 0.0,
            lat: 48.0,
        };
        let scene = Scene {
            origin,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        // Equinox day: sun stays strictly in the southern sky all day at 48°N (declination ~0°),
        // so a north-facing vertical wall is self-shaded all day while a south-facing wall gets strong beam irradiation.
        let start = utc_ms(2024, 3, 20, 0);
        let end = start + 24.0 * 3_600_000.0;

        let south_obs = Observer {
            lon: origin.lon,
            lat: origin.lat,
            height_above_ground: 3.0,
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_2,
                azimuth_rad: PI,
            }),
            linke_turbidity: None,
        };
        let north_obs = Observer {
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_2,
                azimuth_rad: 0.0,
            }),
            ..south_obs
        };

        let south = point_exposure(
            &scene,
            &ExposureRequest {
                observer: south_obs,
                start,
                end,
                interval_minutes: 15.0,
                now: Some(utc_ms(2024, 3, 20, 12)),
            },
            None,
        )
        .expect("south ok");
        let north = point_exposure(
            &scene,
            &ExposureRequest {
                observer: north_obs,
                start,
                end,
                interval_minutes: 15.0,
                now: Some(utc_ms(2024, 3, 20, 12)),
            },
            None,
        )
        .expect("north ok");

        assert!(south.sunny_now);
        assert!(south.direct_sun_hours > 10.0);
        assert!(south.direct_irradiation_wh_per_m2 > 3_500.0);
        assert!(!north.sunny_now);
        assert!(north.direct_sun_hours < 0.5);
        assert!(north.direct_irradiation_wh_per_m2 < 10.0);
    }

    #[test]
    fn rejects_invalid_exposure_requests() {
        let origin = SceneOrigin { lon: 0.0, lat: 0.0 };
        let scene = Scene {
            origin,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let obs = Observer::ground(0.0, 0.0, 1.5);
        assert!(
            point_exposure(
                &scene,
                &ExposureRequest {
                    observer: obs,
                    start: 1000.0,
                    end: 500.0,
                    interval_minutes: 10.0,
                    now: None,
                },
                None
            )
            .is_err()
        );
        assert!(
            point_exposure(
                &scene,
                &ExposureRequest {
                    observer: obs,
                    start: 0.0,
                    end: 1000.0,
                    interval_minutes: 0.0,
                    now: None,
                },
                None
            )
            .is_err()
        );
        // Sub-ULP / sub-second cadence (`1e-18` min) and oversized multi-decade windows fail fast instead of looping.
        assert!(
            point_exposure(
                &scene,
                &ExposureRequest {
                    observer: obs,
                    start: 1_782_000_000_000.0,
                    end: 1_782_000_060_000.0,
                    interval_minutes: 1e-18,
                    now: None,
                },
                None
            )
            .is_err()
        );
        assert!(
            point_exposure(
                &scene,
                &ExposureRequest {
                    observer: obs,
                    start: 0.0,
                    end: 86_400_000.0 * 365.0 * 5.0,
                    interval_minutes: 1.0,
                    now: None,
                },
                None
            )
            .is_err()
        );
    }
}
