//! Annual, monthly, and cardinal-day direct-sun exposure and clear-sky POA irradiation.

use crate::exposure::LimitationCollector;
use crate::scene::{
    Observer, PreparedScene, TerrainInput, days_from_civil, days_in_month, prepare_scene,
    validate_observer,
};
use crate::visibility::{
    When, observer_position_and_ground, resolve_sun_at_coords, visibility_sample_only,
};
use opensun_data_model::{Failure, OpenSunResult, Scene};
use opensun_geometry::Vec3;
use opensun_solar::DEFAULT_LINKE_TURBIDITY;
use serde::{Deserialize, Serialize};

const HOUR_MS: f64 = 3_600_000.0;
const HALF_DAY_MS: f64 = 12.0 * HOUR_MS;
const DAY_MS: f64 = 24.0 * HOUR_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnnualSamplingMode {
    MonthlyRepresentative,
    FullYear,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnualExposureRequest {
    pub observer: Observer,
    pub year: i32,
    pub interval_minutes: f64,
    pub mode: AnnualSamplingMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthlyExposureSummary {
    pub month: u8,
    pub days_in_month: u8,
    pub representative_date_utc: String,
    pub mean_daily_direct_sun_hours: f64,
    pub total_direct_sun_hours: f64,
    pub mean_daily_irradiation_wh_per_m2: f64,
    pub total_irradiation_kwh_per_m2: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardinalDaySummary {
    pub date_utc: String,
    pub direct_sun_hours: f64,
    pub direct_irradiation_wh_per_m2: f64,
    pub peak_direct_irradiance_wm2: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardinalDays {
    pub spring_equinox: CardinalDaySummary,
    pub summer_solstice: CardinalDaySummary,
    pub autumn_equinox: CardinalDaySummary,
    pub winter_solstice: CardinalDaySummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnualExposure {
    pub year: i32,
    pub mode: AnnualSamplingMode,
    pub interval_minutes: f64,
    pub days_evaluated: usize,
    pub annual_direct_sun_hours: f64,
    pub annual_direct_irradiation_kwh_per_m2: f64,
    pub months: Vec<MonthlyExposureSummary>,
    pub cardinal_days: CardinalDays,
    pub limitations: Vec<Failure>,
}

#[derive(Debug, Clone, Copy)]
struct DayMetrics {
    direct_sun_hours: f64,
    direct_irradiation_wh_per_m2: f64,
    peak_direct_irradiance_wm2: f64,
}

fn format_date_utc(year: i32, month: u8, day: u8) -> String {
    if year >= 0 {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        format!("-{:04}-{month:02}-{day:02}", -year)
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_solar_day(
    prepared: &PreparedScene,
    origin: Vec3,
    ground_m: f64,
    observer: &Observer,
    terrain: Option<&TerrainInput>,
    year: i32,
    month: u8,
    day: u8,
    interval_minutes: f64,
    collector: &mut LimitationCollector,
    total_samples: &mut usize,
) -> OpenSunResult<DayMetrics> {
    let utc_midnight = (days_from_civil(year, month, day) as f64) * DAY_MS;
    let noon_utc = utc_midnight + HALF_DAY_MS - (observer.lon / 15.0) * HOUR_MS;
    let start = noon_utc - HALF_DAY_MS;
    let end = noon_utc + HALF_DAY_MS;

    let step_ms = interval_minutes * 60_000.0;
    let half_step_ms = step_ms / 2.0;
    let dt_hours = interval_minutes / 60.0;

    let mut sunny_samples: usize = 0;
    let mut sum_irradiance_wm2 = 0.0;
    let mut peak_direct_irradiance_wm2 = 0.0_f64;

    let mut k: usize = 0;
    loop {
        let t = start + half_step_ms + (k as f64) * step_ms;
        if t >= end {
            break;
        }
        *total_samples += 1;
        let resolved = resolve_sun_at_coords(observer.lon, observer.lat, When::Timestamp(t))?;
        let v = visibility_sample_only(prepared, origin, ground_m, observer, resolved, terrain)?;
        collector.record_all(v.limitations);
        if v.sunny {
            sunny_samples += 1;
        }
        sum_irradiance_wm2 += v.direct_irradiance_wm2;
        peak_direct_irradiance_wm2 = peak_direct_irradiance_wm2.max(v.direct_irradiance_wm2);
        k += 1;
    }

    Ok(DayMetrics {
        direct_sun_hours: (sunny_samples as f64) * dt_hours,
        direct_irradiation_wh_per_m2: sum_irradiance_wm2 * dt_hours,
        peak_direct_irradiance_wm2,
    })
}

fn to_cardinal_summary(year: i32, month: u8, day: u8, m: DayMetrics) -> CardinalDaySummary {
    CardinalDaySummary {
        date_utc: format_date_utc(year, month, day),
        direct_sun_hours: m.direct_sun_hours,
        direct_irradiation_wh_per_m2: m.direct_irradiation_wh_per_m2,
        peak_direct_irradiance_wm2: m.peak_direct_irradiance_wm2,
    }
}

/// Evaluate annual, monthly, and cardinal-day direct-sun exposure and clear-sky direct POA irradiation.
pub fn annual_exposure(
    scene: &Scene,
    request: &AnnualExposureRequest,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<AnnualExposure> {
    validate_observer(&request.observer)?;
    if !(-2000..=6000).contains(&request.year) {
        return Err(Failure::malformed(format!(
            "year must be in [-2000, 6000], got {}",
            request.year
        )));
    }
    if !request.interval_minutes.is_finite()
        || request.interval_minutes <= 0.0
        || request.interval_minutes > 1440.0
    {
        return Err(Failure::malformed(format!(
            "intervalMinutes must be a finite value in (0, 1440], got {}",
            request.interval_minutes
        )));
    }

    let prepared = prepare_scene(scene, terrain)?;
    let (origin, ground_m) = observer_position_and_ground(scene, &request.observer, terrain)?;

    let mut collector = LimitationCollector::default();
    collector.record_all(prepared.limitations.iter().cloned());

    let mut total_samples: usize = 0;
    let mut days_evaluated: usize = 0;
    let mut months = Vec::with_capacity(12);

    let mut spring_metrics: Option<DayMetrics> = None;
    let mut summer_metrics: Option<DayMetrics> = None;
    let mut autumn_metrics: Option<DayMetrics> = None;
    let mut winter_metrics: Option<DayMetrics> = None;

    match request.mode {
        AnnualSamplingMode::MonthlyRepresentative => {
            for month in 1..=12_u8 {
                let dim = days_in_month(request.year, month);
                let dim_f = f64::from(dim);
                let rep = evaluate_solar_day(
                    &prepared,
                    origin,
                    ground_m,
                    &request.observer,
                    terrain,
                    request.year,
                    month,
                    15,
                    request.interval_minutes,
                    &mut collector,
                    &mut total_samples,
                )?;
                days_evaluated += 1;
                let total_wh = rep.direct_irradiation_wh_per_m2 * dim_f;
                months.push(MonthlyExposureSummary {
                    month,
                    days_in_month: dim,
                    representative_date_utc: format_date_utc(request.year, month, 15),
                    mean_daily_direct_sun_hours: rep.direct_sun_hours,
                    total_direct_sun_hours: rep.direct_sun_hours * dim_f,
                    mean_daily_irradiation_wh_per_m2: rep.direct_irradiation_wh_per_m2,
                    total_irradiation_kwh_per_m2: total_wh / 1000.0,
                });
            }
            collector.record(Failure::limitation(
                "annual totals scaled from 12 monthly representative solar days (15th of each month)",
            ));
        }
        AnnualSamplingMode::FullYear => {
            for month in 1..=12_u8 {
                let dim = days_in_month(request.year, month);
                let dim_f = f64::from(dim);
                let mut month_sun_hours = 0.0;
                let mut month_wh = 0.0;
                for day in 1..=dim {
                    let dm = evaluate_solar_day(
                        &prepared,
                        origin,
                        ground_m,
                        &request.observer,
                        terrain,
                        request.year,
                        month,
                        day,
                        request.interval_minutes,
                        &mut collector,
                        &mut total_samples,
                    )?;
                    days_evaluated += 1;
                    month_sun_hours += dm.direct_sun_hours;
                    month_wh += dm.direct_irradiation_wh_per_m2;

                    match (month, day) {
                        (3, 20) => spring_metrics = Some(dm),
                        (6, 21) => summer_metrics = Some(dm),
                        (9, 22) => autumn_metrics = Some(dm),
                        (12, 21) => winter_metrics = Some(dm),
                        _ => {}
                    }
                }
                months.push(MonthlyExposureSummary {
                    month,
                    days_in_month: dim,
                    representative_date_utc: format_date_utc(request.year, month, 15),
                    mean_daily_direct_sun_hours: month_sun_hours / dim_f,
                    total_direct_sun_hours: month_sun_hours,
                    mean_daily_irradiation_wh_per_m2: month_wh / dim_f,
                    total_irradiation_kwh_per_m2: month_wh / 1000.0,
                });
            }
        }
    }

    let mut eval_cardinal = |month: u8, day: u8, cached: Option<DayMetrics>| -> OpenSunResult<CardinalDaySummary> {
        let dm = match cached {
            Some(m) => m,
            None => evaluate_solar_day(
                &prepared,
                origin,
                ground_m,
                &request.observer,
                terrain,
                request.year,
                month,
                day,
                request.interval_minutes,
                &mut collector,
                &mut total_samples,
            )?,
        };
        Ok(to_cardinal_summary(request.year, month, day, dm))
    };

    let cardinal_days = CardinalDays {
        spring_equinox: eval_cardinal(3, 20, spring_metrics)?,
        summer_solstice: eval_cardinal(6, 21, summer_metrics)?,
        autumn_equinox: eval_cardinal(9, 22, autumn_metrics)?,
        winter_solstice: eval_cardinal(12, 21, winter_metrics)?,
    };

    let tl = request
        .observer
        .linke_turbidity
        .unwrap_or(DEFAULT_LINKE_TURBIDITY);
    collector.record(Failure::limitation(format!(
        "clear-sky direct irradiation uses Ineichen-Perez (2002) with Linke turbidity T_L = {tl:.1}; cloud cover and diffuse sky radiation are not modelled"
    )));

    let annual_direct_sun_hours = months.iter().map(|m| m.total_direct_sun_hours).sum();
    let annual_direct_irradiation_kwh_per_m2 = months
        .iter()
        .map(|m| m.total_irradiation_kwh_per_m2)
        .sum();

    Ok(AnnualExposure {
        year: request.year,
        mode: request.mode,
        interval_minutes: request.interval_minutes,
        days_evaluated,
        annual_direct_sun_hours,
        annual_direct_irradiation_kwh_per_m2,
        months,
        cardinal_days,
        limitations: collector.finish(total_samples),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensun_data_model::{
        BuildingObstacle, Footprint, Geometry, HeightQuality, PhenologyWindow, Position,
        SceneOrigin, Source, Transmission, VegetationObstacle,
    };
    use opensun_geometry::{LonLatDeg, Vec2, enu_to_lon_lat};
    use opensun_solar::SurfaceOrientation;
    use std::f64::consts::{FRAC_PI_2, PI};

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
    fn representative_vs_full_year_agreement_and_limitations() {
        let origin = SceneOrigin {
            lon: 11.58,
            lat: 48.14,
        };
        let scene = Scene {
            origin,
            buildings: vec![BuildingObstacle {
                id: "south-block".to_string(),
                footprint: Footprint::Polygon(vec![rect_at(origin, -8.0, 8.0, -25.0, -15.0)]),
                base_height: 0.0,
                roof_height: 10.0,
                height_quality: HeightQuality::Surveyed,
                source: Source {
                    provider: "test".to_string(),
                    source_id: "b1".to_string(),
                },
                quality: None,
                height_method: None,
                roof: None,
                conflicts: None,
                merged_from: None,
            }],
            vegetation: vec![],
            terrain: None,
        };
        let observer = Observer::ground(origin.lon, origin.lat, 1.6);

        let rep = annual_exposure(
            &scene,
            &AnnualExposureRequest {
                observer,
                year: 2024,
                interval_minutes: 15.0,
                mode: AnnualSamplingMode::MonthlyRepresentative,
            },
            None,
        )
        .expect("representative ok");

        let full = annual_exposure(
            &scene,
            &AnnualExposureRequest {
                observer,
                year: 2024,
                interval_minutes: 15.0,
                mode: AnnualSamplingMode::FullYear,
            },
            None,
        )
        .expect("full year ok");

        assert_eq!(rep.days_evaluated, 12);
        assert_eq!(full.days_evaluated, 366);
        assert_eq!(rep.months.len(), 12);
        assert_eq!(full.months.len(), 12);

        // Cardinal days are identical regardless of annual integration mode.
        assert_eq!(rep.cardinal_days, full.cardinal_days);

        // 12 representative days approximate the 366-day full-year integral closely (< 3% error).
        let hours_rel_err = (rep.annual_direct_sun_hours - full.annual_direct_sun_hours).abs()
            / full.annual_direct_sun_hours;
        let irrad_rel_err = (rep.annual_direct_irradiation_kwh_per_m2
            - full.annual_direct_irradiation_kwh_per_m2)
            .abs()
            / full.annual_direct_irradiation_kwh_per_m2;
        assert!(hours_rel_err < 0.03, "hours_rel_err = {hours_rel_err}");
        assert!(irrad_rel_err < 0.03, "irrad_rel_err = {irrad_rel_err}");

        // Provenance / limitations check.
        assert!(rep.limitations.iter().any(|l| {
            l.detail()
                == "annual totals scaled from 12 monthly representative solar days (15th of each month)"
        }));
        assert!(!full.limitations.iter().any(|l| {
            l.detail()
                == "annual totals scaled from 12 monthly representative solar days (15th of each month)"
        }));
        for res in [&rep, &full] {
            assert!(res.limitations.iter().any(|l| {
                l.detail()
                    == "clear-sky direct irradiation uses Ineichen-Perez (2002) with Linke turbidity T_L = 3.0; cloud cover and diffuse sky radiation are not modelled"
            }));
        }
    }

    #[test]
    fn leap_year_366_days_vs_common_year_365_days_and_polar_day_no_double_count() {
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
        let observer = Observer::ground(origin.lon, origin.lat, 1.5);

        let leap = annual_exposure(
            &scene,
            &AnnualExposureRequest {
                observer,
                year: 2024,
                interval_minutes: 30.0,
                mode: AnnualSamplingMode::FullYear,
            },
            None,
        )
        .expect("leap ok");

        let common = annual_exposure(
            &scene,
            &AnnualExposureRequest {
                observer,
                year: 2023,
                interval_minutes: 30.0,
                mode: AnnualSamplingMode::FullYear,
            },
            None,
        )
        .expect("common ok");

        assert_eq!(leap.days_evaluated, 366);
        assert_eq!(leap.months[1].days_in_month, 29);
        assert_eq!(common.days_evaluated, 365);
        assert_eq!(common.months[1].days_in_month, 28);
        assert!(leap.months[1].total_direct_sun_hours > common.months[1].total_direct_sun_hours);

        // Polar day at 69.65°N on summer solstice: 24.0 h exact (never double-counts midnight).
        assert_eq!(leap.cardinal_days.summer_solstice.direct_sun_hours, 24.0);
        assert_eq!(leap.cardinal_days.winter_solstice.direct_sun_hours, 0.0);
        assert_eq!(
            leap.cardinal_days
                .winter_solstice
                .direct_irradiation_wh_per_m2,
            0.0
        );
    }

    #[test]
    fn northern_and_southern_solstice_monotonicity() {
        // Northern Hemisphere (50°N): summer solstice > equinoxes > winter solstice.
        let nh_origin = SceneOrigin {
            lon: 8.68,
            lat: 50.11,
        };
        let nh_scene = Scene {
            origin: nh_origin,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let nh = annual_exposure(
            &nh_scene,
            &AnnualExposureRequest {
                observer: Observer::ground(nh_origin.lon, nh_origin.lat, 1.5),
                year: 2024,
                interval_minutes: 10.0,
                mode: AnnualSamplingMode::MonthlyRepresentative,
            },
            None,
        )
        .expect("nh ok");

        let cd = &nh.cardinal_days;
        assert!(cd.summer_solstice.direct_sun_hours > cd.spring_equinox.direct_sun_hours);
        assert!(cd.summer_solstice.direct_sun_hours > cd.autumn_equinox.direct_sun_hours);
        assert!(cd.spring_equinox.direct_sun_hours > cd.winter_solstice.direct_sun_hours);
        assert!(cd.autumn_equinox.direct_sun_hours > cd.winter_solstice.direct_sun_hours);

        assert!(
            cd.summer_solstice.direct_irradiation_wh_per_m2
                > cd.spring_equinox.direct_irradiation_wh_per_m2
        );
        assert!(
            cd.spring_equinox.direct_irradiation_wh_per_m2
                > cd.winter_solstice.direct_irradiation_wh_per_m2
        );
        assert!(
            cd.summer_solstice.peak_direct_irradiance_wm2
                > cd.winter_solstice.peak_direct_irradiance_wm2
        );

        // Mean daily irradiation climbs monotonically Jan (m=1) -> Jun (m=6) and falls Jun -> Dec (m=12).
        for m in 0..5 {
            assert!(
                nh.months[m + 1].mean_daily_irradiation_wh_per_m2
                    > nh.months[m].mean_daily_irradiation_wh_per_m2
            );
        }
        for m in 5..11 {
            assert!(
                nh.months[m].mean_daily_irradiation_wh_per_m2
                    > nh.months[m + 1].mean_daily_irradiation_wh_per_m2
            );
        }

        // Southern Hemisphere (33.87°S, Sydney-like): Dec 21 > equinoxes > Jun 21.
        let sh_origin = SceneOrigin {
            lon: 151.21,
            lat: -33.87,
        };
        let sh_scene = Scene {
            origin: sh_origin,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let sh = annual_exposure(
            &sh_scene,
            &AnnualExposureRequest {
                observer: Observer::ground(sh_origin.lon, sh_origin.lat, 1.5),
                year: 2024,
                interval_minutes: 10.0,
                mode: AnnualSamplingMode::MonthlyRepresentative,
            },
            None,
        )
        .expect("sh ok");
        assert!(
            sh.cardinal_days
                .winter_solstice
                .direct_irradiation_wh_per_m2
                > sh.cardinal_days.spring_equinox.direct_irradiation_wh_per_m2
        );
        assert!(
            sh.cardinal_days
                .spring_equinox
                .direct_irradiation_wh_per_m2
                > sh.cardinal_days
                    .summer_solstice
                    .direct_irradiation_wh_per_m2
        );
    }

    #[test]
    fn deciduous_phenology_and_oriented_facade_in_annual_exposure() {
        let origin = SceneOrigin {
            lon: 0.0,
            lat: 48.0,
        };
        let make_scene = |phenology: Option<PhenologyWindow>| Scene {
            origin,
            buildings: vec![],
            vegetation: vec![VegetationObstacle {
                id: "beech".to_string(),
                geometry: Geometry::Polygon(vec![rect_at(origin, -40.0, 40.0, -50.0, -1.0)]),
                base_height: 0.0,
                top_height: 30.0,
                transmission: Transmission { direct: 0.15 },
                phenology,
                source: Source {
                    provider: "test".to_string(),
                    source_id: "beech".to_string(),
                },
                kind: None,
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            }],
            terrain: None,
        };

        let south_facade = Observer {
            lon: origin.lon,
            lat: origin.lat,
            height_above_ground: 2.0,
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_2,
                azimuth_rad: PI,
            }),
            linke_turbidity: Some(3.2),
        };

        let deciduous = annual_exposure(
            &make_scene(Some(PhenologyWindow {
                leaf_on_start: 105,
                leaf_on_end: 290,
            })),
            &AnnualExposureRequest {
                observer: south_facade,
                year: 2024,
                interval_minutes: 15.0,
                mode: AnnualSamplingMode::MonthlyRepresentative,
            },
            None,
        )
        .expect("deciduous ok");

        let evergreen = annual_exposure(
            &make_scene(None),
            &AnnualExposureRequest {
                observer: south_facade,
                year: 2024,
                interval_minutes: 15.0,
                mode: AnnualSamplingMode::MonthlyRepresentative,
            },
            None,
        )
        .expect("evergreen ok");

        // Summer month (June, index 5) is leaf-on -> identical irradiation.
        assert!(
            (deciduous.months[5].total_irradiation_kwh_per_m2
                - evergreen.months[5].total_irradiation_kwh_per_m2)
                .abs()
                < 1e-9
        );
        // Winter month (January, index 0) is leaf-off -> 0.55 vs 0.15 transmission boosts winter solar gain!
        assert!(
            deciduous.months[0].total_irradiation_kwh_per_m2
                > 3.0 * evergreen.months[0].total_irradiation_kwh_per_m2
        );
        assert!(
            deciduous.annual_direct_irradiation_kwh_per_m2
                > evergreen.annual_direct_irradiation_kwh_per_m2
        );
        assert!(deciduous.limitations.iter().any(|l| {
            l.detail().contains("Konarska et al. 2014")
        }));
        assert!(deciduous.limitations.iter().any(|l| {
            l.detail().contains("Linke turbidity T_L = 3.2")
        }));
    }
}