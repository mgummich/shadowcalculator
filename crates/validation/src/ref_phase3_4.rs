//! Phase 3 & Phase 4 scientific reference scenes (`REF-09..REF-11`) and metamorphic properties (`REF-12`).

use crate::fixtures::{
    DQ_ORIGIN, dq_candidate, dq_height, dq_quality, dq_rect, enu_rect_ring_deg, max_shadow_n,
    osm_node, overpass_doc, square_building, utc_ms,
};
use opensun_analysis::{
    AnnualAnalysisRequest, ConflateOptions, PointAnalysisRequest, ZeroClock, analyze_annual,
    analyze_point, conflate_buildings, import_provider_json,
};
use opensun_data_model::{
    CrossRef, DataQualityLevel, DataSourceRef, Geometry, HeightMethod, HeightQuality,
    PhenologyWindow, Scene, SceneOrigin, Source, Transmission, VegetationObstacle,
};
use opensun_geometry::{LonLatDeg, PrismShadow, Vec2, enu_to_lon_lat, point_in_projected_shadow};
use opensun_provider_osm::{OsmParseOptions, parse_overpass_candidates};
use opensun_shadow_cpu::{
    AnnualExposureRequest, AnnualSamplingMode, ExposureRequest, LEAF_OFF_TRANSMISSION, Observer,
    Occlusion, SUNNY_TRANSMISSION_THRESHOLD, SunAngles, When, annual_exposure, is_leaf_on_day,
    point_exposure, point_sun_visibility, projected_shadows,
};
use opensun_solar::{
    ClearSkyDniInput, DEFAULT_LINKE_TURBIDITY, EnuVector, HORIZONTAL_SURFACE,
    PlaneOfArrayIrradianceInput, SOLAR_CONSTANT_WM2, SunPositionInput, SurfaceOrientation,
    clear_sky_direct_normal_irradiance, clear_sky_ghi_ineichen, extraterrestrial_normal_irradiance,
    get_sun_position, plane_of_array_direct_irradiance, surface_cos_incidence, surface_normal_enu,
};
use serde_json::json;
use std::f64::consts::{FRAC_PI_2, PI};

const DEG: f64 = PI / 180.0;
const TOL_M: f64 = 1e-6;

fn empty_scene(origin: SceneOrigin) -> Scene {
    Scene {
        origin,
        buildings: Vec::new(),
        vegetation: Vec::new(),
        terrain: None,
    }
}

// ---------------------------------------------------------------------------
// REF-09 — oriented facade & tilted-plane incidence
// ---------------------------------------------------------------------------

#[test]
fn ref09_oriented_facades_tilted_roof_self_shading_and_horizontal_parity() {
    let origin = SceneOrigin {
        lon: 11.58,
        lat: 48.14,
    };
    let scene = empty_scene(origin);

    let south_facade = SurfaceOrientation {
        tilt_rad: FRAC_PI_2,
        azimuth_rad: PI,
    };
    let north_facade = SurfaceOrientation {
        tilt_rad: FRAC_PI_2,
        azimuth_rad: 0.0,
    };
    let east_facade = SurfaceOrientation {
        tilt_rad: FRAC_PI_2,
        azimuth_rad: FRAC_PI_2,
    };
    let west_facade = SurfaceOrientation {
        tilt_rad: FRAC_PI_2,
        azimuth_rad: 3.0 * FRAC_PI_2,
    };

    // Outward ENU unit normals for the four cardinal vertical facades.
    let n_s = surface_normal_enu(south_facade).unwrap();
    assert!(n_s.e.abs() < 1e-12 && (n_s.n + 1.0).abs() < 1e-12 && n_s.u.abs() < 1e-12);
    let n_n = surface_normal_enu(north_facade).unwrap();
    assert!(n_n.e.abs() < 1e-12 && (n_n.n - 1.0).abs() < 1e-12 && n_n.u.abs() < 1e-12);
    let n_e = surface_normal_enu(east_facade).unwrap();
    assert!((n_e.e - 1.0).abs() < 1e-12 && n_e.n.abs() < 1e-12 && n_e.u.abs() < 1e-12);
    let n_w = surface_normal_enu(west_facade).unwrap();
    assert!((n_w.e + 1.0).abs() < 1e-12 && n_w.n.abs() < 1e-12 && n_w.u.abs() < 1e-12);

    let obs_with = |surface: Option<SurfaceOrientation>| Observer {
        lon: origin.lon,
        lat: origin.lat,
        height_above_ground: 2.0,
        surface,
        linke_turbidity: None,
    };

    // Sun at 30 deg altitude due South (azimuth = PI) in an empty scene (zero obstacles).
    let sun_30_south = When::Angles(SunAngles {
        altitude_rad: 30.0 * DEG,
        azimuth_rad: PI,
    });

    // South facade receives direct beam at cos(30 deg).
    let v_south =
        point_sun_visibility(&scene, &obs_with(Some(south_facade)), sun_30_south, None).unwrap();
    assert!(v_south.sunny);
    assert_eq!(v_south.occlusion, Occlusion::Clear);
    assert!((v_south.cos_incidence - (30.0 * DEG).cos()).abs() < 1e-12);
    assert!((v_south.direct_irradiance_wm2 - v_south.dni_wm2 * (30.0 * DEG).cos()).abs() < 1e-9);

    // North facade is self-shaded (`cos_incidence = -cos(30 deg) < 0`) despite zero obstacles.
    let v_north =
        point_sun_visibility(&scene, &obs_with(Some(north_facade)), sun_30_south, None).unwrap();
    assert!(!v_north.sunny);
    assert_eq!(v_north.attenuation, 0.0);
    assert_eq!(v_north.direct_irradiance_wm2, 0.0);
    match v_north.occlusion {
        Occlusion::SurfaceSelfShaded { cos_incidence } => {
            assert!((cos_incidence + (30.0 * DEG).cos()).abs() < 1e-12);
        }
        other => panic!("expected SurfaceSelfShaded on north facade, got {other:?}"),
    }

    // East & West facades are grazing/parallel (`|cos_incidence| < 1e-15`) at due-South sun ->
    // 0 W/m² and classified as `Occlusion::SurfaceSelfShaded` (`SELF_SHADE_COS_EPS = 1e-12`).
    for wall in [east_facade, west_facade] {
        let v_grazing =
            point_sun_visibility(&scene, &obs_with(Some(wall)), sun_30_south, None).unwrap();
        assert!(v_grazing.cos_incidence.abs() < 1e-15);
        assert!(!v_grazing.sunny);
        assert_eq!(v_grazing.attenuation, 0.0);
        assert_eq!(v_grazing.direct_irradiance_wm2, 0.0);
        assert!(matches!(
            v_grazing.occlusion,
            Occlusion::SurfaceSelfShaded { .. }
        ));
    }

    // Sun at 150 deg SE: East facade lit (`cos(60°) = 0.5`), West facade self-shaded (`cos(-120°) = -0.5`).
    let sun_30_se = When::Angles(SunAngles {
        altitude_rad: 30.0 * DEG,
        azimuth_rad: 150.0 * DEG,
    });
    let v_east_se =
        point_sun_visibility(&scene, &obs_with(Some(east_facade)), sun_30_se, None).unwrap();
    assert!(v_east_se.sunny);
    assert_eq!(v_east_se.occlusion, Occlusion::Clear);
    let v_west_se =
        point_sun_visibility(&scene, &obs_with(Some(west_facade)), sun_30_se, None).unwrap();
    assert!(!v_west_se.sunny);
    assert_eq!(v_west_se.direct_irradiance_wm2, 0.0);
    assert!(matches!(
        v_west_se.occlusion,
        Occlusion::SurfaceSelfShaded { .. }
    ));

    // Morning due-East sun (25 deg altitude, azimuth = PI/2): East lit, West self-shaded.
    let sun_25_east = When::Angles(SunAngles {
        altitude_rad: 25.0 * DEG,
        azimuth_rad: FRAC_PI_2,
    });
    let v_east_am =
        point_sun_visibility(&scene, &obs_with(Some(east_facade)), sun_25_east, None).unwrap();
    assert!(v_east_am.sunny);
    assert_eq!(v_east_am.occlusion, Occlusion::Clear);
    assert!((v_east_am.cos_incidence - (25.0 * DEG).cos()).abs() < 1e-12);

    let v_west_am =
        point_sun_visibility(&scene, &obs_with(Some(west_facade)), sun_25_east, None).unwrap();
    assert!(!v_west_am.sunny);
    assert!(matches!(
        v_west_am.occlusion,
        Occlusion::SurfaceSelfShaded { .. }
    ));
    assert_eq!(v_west_am.direct_irradiance_wm2, 0.0);

    // Afternoon due-West sun (25 deg altitude, azimuth = 3*PI/2): West lit, East self-shaded.
    let sun_25_west = When::Angles(SunAngles {
        altitude_rad: 25.0 * DEG,
        azimuth_rad: 3.0 * FRAC_PI_2,
    });
    let v_west_pm =
        point_sun_visibility(&scene, &obs_with(Some(west_facade)), sun_25_west, None).unwrap();
    assert!(v_west_pm.sunny);
    assert_eq!(v_west_pm.occlusion, Occlusion::Clear);
    assert!((v_west_pm.cos_incidence - (25.0 * DEG).cos()).abs() < 1e-12);

    let v_east_pm =
        point_sun_visibility(&scene, &obs_with(Some(east_facade)), sun_25_west, None).unwrap();
    assert!(!v_east_pm.sunny);
    assert!(matches!(
        v_east_pm.occlusion,
        Occlusion::SurfaceSelfShaded { .. }
    ));

    // 60 deg tilted south roof is exactly normal (`cos_incidence == 1.0`) to a 30 deg south sun.
    let roof_60_south = SurfaceOrientation {
        tilt_rad: 60.0 * DEG,
        azimuth_rad: PI,
    };
    assert!(
        (surface_cos_incidence(30.0 * DEG, PI, Some(roof_60_south)).unwrap() - 1.0).abs() < 1e-12
    );
    let v_roof =
        point_sun_visibility(&scene, &obs_with(Some(roof_60_south)), sun_30_south, None).unwrap();
    assert!(v_roof.sunny);
    assert_eq!(v_roof.occlusion, Occlusion::Clear);
    assert!((v_roof.cos_incidence - 1.0).abs() < 1e-12);
    assert!((v_roof.direct_irradiance_wm2 - v_roof.dni_wm2).abs() < 1e-9);

    // Horizontal `tilt = 0` parity: None vs HORIZONTAL_SURFACE vs arbitrary azimuth at tilt = 0.
    let horiz_rotated = SurfaceOrientation {
        tilt_rad: 0.0,
        azimuth_rad: 2.137,
    };
    assert_eq!(
        surface_normal_enu(horiz_rotated).unwrap(),
        EnuVector {
            e: 0.0,
            n: 0.0,
            u: 1.0
        }
    );
    for alt_deg in [-10.0, 0.0, 15.0, 45.0, 75.0] {
        let when = When::Angles(SunAngles {
            altitude_rad: alt_deg * DEG,
            azimuth_rad: 1.9,
        });
        let v_none = point_sun_visibility(&scene, &obs_with(None), when, None).unwrap();
        let v_h0 =
            point_sun_visibility(&scene, &obs_with(Some(HORIZONTAL_SURFACE)), when, None).unwrap();
        let v_hr =
            point_sun_visibility(&scene, &obs_with(Some(horiz_rotated)), when, None).unwrap();
        assert_eq!(v_none, v_h0);
        assert_eq!(v_none, v_hr);
    }
}

// ---------------------------------------------------------------------------
// REF-10 — clear-sky Ineichen-Perez DNI & POA irradiance
// ---------------------------------------------------------------------------

#[test]
fn ref10_clear_sky_ineichen_perez_dni_poa_orbit_monotonicity_and_daily_irradiation() {
    let origin = SceneOrigin {
        lon: 11.58,
        lat: 48.14,
    };
    let scene = empty_scene(origin);
    let observer = Observer::ground(origin.lon, origin.lat, 0.0);

    // 1. 0 W/m² at and below geometric horizon.
    for alt_deg in [-45.0, -5.0, -0.1, 0.0] {
        let dni = clear_sky_direct_normal_irradiance(ClearSkyDniInput {
            altitude_rad: alt_deg * DEG,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(dni, 0.0, "DNI must be 0 at/below horizon ({alt_deg} deg)");

        let poa = plane_of_array_direct_irradiance(PlaneOfArrayIrradianceInput {
            altitude_rad: alt_deg * DEG,
            azimuth_rad: PI,
            attenuation: 1.0,
            surface: None,
            earth_sun_distance_au: 1.0,
            elevation_metres: 0.0,
            linke_turbidity: DEFAULT_LINKE_TURBIDITY,
        })
        .unwrap();
        assert_eq!(poa.dni_wm2, 0.0);
        assert_eq!(poa.poa_direct_wm2, 0.0);

        let vis = point_sun_visibility(
            &scene,
            &observer,
            When::Angles(SunAngles {
                altitude_rad: alt_deg * DEG,
                azimuth_rad: PI,
            }),
            None,
        )
        .unwrap();
        assert_eq!(vis.occlusion, Occlusion::SunBelowHorizon);
        assert_eq!(vis.dni_wm2, 0.0);
        assert_eq!(vis.direct_irradiance_wm2, 0.0);
    }

    // 2. Horizontal clear surface: POA == DNI * sin(altitude), and DNI strictly increases with altitude.
    let mut prev_dni = 0.0;
    for alt_deg in [5.0, 15.0, 30.0, 45.0, 60.0, 75.0, 90.0] {
        let alt = alt_deg * DEG;
        let vis = point_sun_visibility(
            &scene,
            &observer,
            When::Angles(SunAngles {
                altitude_rad: alt,
                azimuth_rad: PI,
            }),
            None,
        )
        .unwrap();
        assert!(
            vis.dni_wm2 > prev_dni,
            "DNI must increase strictly with altitude ({alt_deg} deg)"
        );
        assert!(vis.dni_wm2 <= SOLAR_CONSTANT_WM2);
        assert!((vis.direct_irradiance_wm2 - vis.dni_wm2 * alt.sin()).abs() < 1e-9);
        prev_dni = vis.dni_wm2;
    }

    // 3. Canopy `transmission.direct` scales POA linearly.
    let sun_45 = When::Angles(SunAngles {
        altitude_rad: 45.0 * DEG,
        azimuth_rad: PI,
    });
    let clear_vis = point_sun_visibility(&scene, &observer, sun_45, None).unwrap();
    let canopy_ring = enu_rect_ring_deg(origin, -20.0, 20.0, -25.0, -2.0);
    for tau in [0.05, 0.25, 0.50, 0.80] {
        let veg_scene = Scene {
            origin,
            buildings: Vec::new(),
            vegetation: vec![VegetationObstacle {
                id: "canopy".to_string(),
                geometry: Geometry::Polygon(vec![canopy_ring.clone()]),
                base_height: 0.0,
                top_height: 20.0,
                transmission: Transmission { direct: tau },
                phenology: None,
                source: Source {
                    provider: "reference-fixture".to_string(),
                    source_id: "canopy".to_string(),
                },
                kind: None,
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            }],
            terrain: None,
        };
        let shaded_vis = point_sun_visibility(&veg_scene, &observer, sun_45, None).unwrap();
        assert!((shaded_vis.attenuation - tau).abs() < 1e-12);
        assert!((shaded_vis.dni_wm2 - clear_vis.dni_wm2).abs() < 1e-12);
        assert!(
            (shaded_vis.direct_irradiance_wm2 - tau * clear_vis.direct_irradiance_wm2).abs() < 1e-9
        );
    }

    // 4. Perihelion `earth_sun_distance_au` < 1 < aphelion, scaling extraterrestrial irradiance inversely.
    let perihelion = get_sun_position(SunPositionInput {
        latitude: 0.0,
        longitude: 0.0,
        timestamp: utc_ms(2024, 1, 3, 12, 0, 0),
    });
    let aphelion = get_sun_position(SunPositionInput {
        latitude: 0.0,
        longitude: 0.0,
        timestamp: utc_ms(2024, 7, 5, 12, 0, 0),
    });
    assert!(
        perihelion.earth_sun_distance_au < 1.0 && 1.0 < aphelion.earth_sun_distance_au,
        "expected perihelion ({}) < 1 AU < aphelion ({})",
        perihelion.earth_sun_distance_au,
        aphelion.earth_sun_distance_au
    );
    let e0_jan = extraterrestrial_normal_irradiance(perihelion.earth_sun_distance_au).unwrap();
    let e0_jul = extraterrestrial_normal_irradiance(aphelion.earth_sun_distance_au).unwrap();
    assert!(e0_jan > SOLAR_CONSTANT_WM2 && SOLAR_CONSTANT_WM2 > e0_jul);

    // 5. Quantitative Ineichen-Perez (2002 + Erratum) DNI & GHI reference vectors across
    //    elevations {0, 500, 2000, 3000, 6000} m, altitudes {10, 30, 45, 75} deg, and T_L {1.5, 3.0, 5.5}.
    let reference_vectors: &[(f64, f64, f64, f64, f64)] = &[
        // (alt_deg, elev_m, linke_turbidity, expected_dni_wm2, expected_ghi_wm2)
        (10.0, 0.0, 3.0, 415.241_990, 134.079_518),
        (30.0, 0.0, 3.0, 786.319_911, 485.178_707),
        (45.0, 0.0, 1.5, 1_046.289_588, 784.050_248),
        (45.0, 0.0, 3.0, 872.909_265, 722.339_992),
        (45.0, 0.0, 5.5, 635.295_733, 630.092_919),
        (75.0, 0.0, 3.0, 934.257_374, 1_022.732_698),
        (30.0, 500.0, 3.0, 813.003_489, 488.669_535),
        (30.0, 2000.0, 3.0, 896.995_556, 543.479_948),
        (45.0, 3000.0, 1.5, 1_173.718_493, 886.765_557),
        (75.0, 6000.0, 1.5, 1_343.885_830, 1_452.454_643),
    ];
    for &(alt_deg, elev_m, tl, exp_dni, exp_ghi) in reference_vectors {
        let inp = ClearSkyDniInput {
            altitude_rad: alt_deg * DEG,
            earth_sun_distance_au: 1.0,
            elevation_metres: elev_m,
            linke_turbidity: tl,
        };
        let dni = clear_sky_direct_normal_irradiance(inp).unwrap();
        let ghi = clear_sky_ghi_ineichen(inp).unwrap();
        assert!(
            (dni - exp_dni).abs() < 1e-3,
            "DNI mismatch at alt={alt_deg}°, h={elev_m} m, T_L={tl}: got {dni}, expected {exp_dni}"
        );
        assert!(
            (ghi - exp_ghi).abs() < 1e-3,
            "GHI mismatch at alt={alt_deg}°, h={elev_m} m, T_L={tl}: got {ghi}, expected {exp_ghi}"
        );
        assert!(dni <= SOLAR_CONSTANT_WM2);
        assert!(dni * (alt_deg * DEG).sin() <= ghi + 1e-9);
    }

    // 6. Site elevation & Linke turbidity monotonicity.
    let mut prev_elev_dni = 0.0;
    for elev_m in [0.0, 500.0, 1500.0, 3000.0] {
        let dni = clear_sky_direct_normal_irradiance(ClearSkyDniInput {
            altitude_rad: 35.0 * DEG,
            earth_sun_distance_au: 1.0,
            elevation_metres: elev_m,
            linke_turbidity: 3.0,
        })
        .unwrap();
        assert!(
            dni > prev_elev_dni,
            "DNI must increase with site elevation ({elev_m} m)"
        );
        prev_elev_dni = dni;
    }

    let mut prev_tl_dni = f64::INFINITY;
    for tl in [1.5, 2.5, 3.5, 5.0, 7.0] {
        let dni = clear_sky_direct_normal_irradiance(ClearSkyDniInput {
            altitude_rad: 35.0 * DEG,
            earth_sun_distance_au: 1.0,
            elevation_metres: 0.0,
            linke_turbidity: tl,
        })
        .unwrap();
        assert!(
            dni < prev_tl_dni,
            "DNI must decrease strictly as Linke turbidity increases (T_L = {tl})"
        );
        assert!(dni > 0.0);
        prev_tl_dni = dni;
    }

    // 7. Daily `direct_irradiation_wh_per_m2` positive in sun, 0 in polar night, and exact 24.0 h on polar day via `analyze_point`.
    let sunny_day = point_exposure(
        &scene,
        &ExposureRequest {
            observer,
            start: utc_ms(2024, 6, 21, 0, 0, 0),
            end: utc_ms(2024, 6, 21, 23, 50, 0),
            interval_minutes: 10.0,
            now: None,
        },
        None,
    )
    .unwrap();
    assert!(sunny_day.direct_sun_hours > 15.0);
    assert!(sunny_day.direct_irradiation_wh_per_m2 > 5_000.0);
    assert!(sunny_day.peak_direct_irradiance_wm2 > 700.0);

    let polar_origin = SceneOrigin {
        lon: 18.96,
        lat: 69.65,
    };
    let polar_scene = empty_scene(polar_origin);
    let polar_night = point_exposure(
        &polar_scene,
        &ExposureRequest {
            observer: Observer::ground(polar_origin.lon, polar_origin.lat, 0.0),
            start: utc_ms(2024, 12, 21, 0, 0, 0),
            end: utc_ms(2024, 12, 21, 23, 0, 0),
            interval_minutes: 60.0,
            now: None,
        },
        None,
    )
    .unwrap();
    assert_eq!(polar_night.direct_sun_hours, 0.0);
    assert_eq!(polar_night.direct_irradiation_wh_per_m2, 0.0);
    assert_eq!(polar_night.peak_direct_irradiance_wm2, 0.0);

    // Polar summer solstice via `analyze_point` (`69.65° N`, 5 min default interval -> 288 midpoints == 24.0 h exact).
    let polar_loaded =
        import_provider_json(r#"{"elements":[]}"#, polar_origin, None, &ZeroClock).unwrap();
    let polar_day_pt = analyze_point(
        &PointAnalysisRequest {
            loaded: &polar_loaded,
            lon: polar_origin.lon,
            lat: polar_origin.lat,
            observer_height_metres: Some(0.0),
            timestamp: utc_ms(2026, 6, 21, 12, 0, 0),
            interval_minutes: None,
            surface: None,
            linke_turbidity: None,
        },
        &ZeroClock,
    )
    .unwrap();
    assert_eq!(polar_day_pt.exposure.sample_count, 288);
    assert_eq!(polar_day_pt.exposure.direct_sun_hours, 24.0);

    let polar_day_15m = analyze_point(
        &PointAnalysisRequest {
            loaded: &polar_loaded,
            lon: polar_origin.lon,
            lat: polar_origin.lat,
            observer_height_metres: Some(0.0),
            timestamp: utc_ms(2026, 6, 21, 12, 0, 0),
            interval_minutes: Some(15.0),
            surface: None,
            linke_turbidity: None,
        },
        &ZeroClock,
    )
    .unwrap();
    let polar_ann = analyze_annual(
        &AnnualAnalysisRequest {
            loaded: &polar_loaded,
            lon: polar_origin.lon,
            lat: polar_origin.lat,
            year: 2026,
            observer_height_metres: Some(0.0),
            interval_minutes: Some(15.0),
            mode: Some(AnnualSamplingMode::MonthlyRepresentative),
            surface: None,
            linke_turbidity: None,
        },
        &ZeroClock,
    )
    .unwrap();
    assert_eq!(
        polar_day_15m.exposure.direct_sun_hours,
        polar_ann
            .annual
            .cardinal_days
            .summer_solstice
            .direct_sun_hours
    );
    assert!(
        (polar_day_15m.exposure.direct_irradiation_wh_per_m2
            - polar_ann
                .annual
                .cardinal_days
                .summer_solstice
                .direct_irradiation_wh_per_m2)
            .abs()
            < 1e-9
    );
}

// ---------------------------------------------------------------------------
// REF-11 — deciduous phenology (NH, SH wrapped, empty window, When::Angles)
// ---------------------------------------------------------------------------

#[test]
fn ref11_deciduous_phenology_nh_sh_empty_window_and_angle_only_fallback() {
    // Verify OSM boundary parser assigns NH [121, 305) and SH [305, 121) deciduous windows.
    let osm_trees = overpass_doc(vec![
        osm_node(
            1,
            0.0,
            48.0,
            Some(&[("natural", "tree"), ("leaf_cycle", "deciduous")]),
        ),
        osm_node(
            2,
            0.0,
            -34.0,
            Some(&[("natural", "tree"), ("leaf_cycle", "deciduous")]),
        ),
    ]);
    let parsed_trees =
        parse_overpass_candidates(&osm_trees, &OsmParseOptions::default()).expect("parse trees");
    assert_eq!(
        parsed_trees
            .vegetation
            .iter()
            .find(|v| v.id == "node/1")
            .unwrap()
            .phenology,
        Some(PhenologyWindow {
            leaf_on_start: 121,
            leaf_on_end: 305
        })
    );
    assert_eq!(
        parsed_trees
            .vegetation
            .iter()
            .find(|v| v.id == "node/2")
            .unwrap()
            .phenology,
        Some(PhenologyWindow {
            leaf_on_start: 305,
            leaf_on_end: 121
        })
    );

    // 1. Northern Hemisphere (+48° N, 0° E): canopy south of observer, window [121, 305).
    let nh_origin = SceneOrigin {
        lon: 0.0,
        lat: 48.0,
    };
    let nh_window = PhenologyWindow {
        leaf_on_start: 121,
        leaf_on_end: 305,
    };
    let nh_scene = Scene {
        origin: nh_origin,
        buildings: Vec::new(),
        vegetation: vec![VegetationObstacle {
            id: "nh-oak".to_string(),
            geometry: Geometry::Polygon(vec![enu_rect_ring_deg(
                nh_origin, -30.0, 30.0, -30.0, -1.0,
            )]),
            base_height: 0.0,
            top_height: 30.0,
            transmission: Transmission { direct: 0.05 },
            phenology: Some(nh_window),
            source: Source {
                provider: "reference-fixture".to_string(),
                source_id: "nh-oak".to_string(),
            },
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        }],
        terrain: None,
    };
    let nh_obs = Observer::ground(nh_origin.lon, nh_origin.lat, 1.5);

    // Summer Jun 21 12:00 UTC (leaf-on -> 0.05 < 0.5 -> shaded, no Konarska bare-crown caveat).
    let nh_summer = point_sun_visibility(
        &nh_scene,
        &nh_obs,
        When::Timestamp(utc_ms(2024, 6, 21, 12, 0, 0)),
        None,
    )
    .unwrap();
    assert_eq!(
        nh_summer.occlusion,
        Occlusion::Vegetation {
            obstacle_ids: vec!["nh-oak".to_string()]
        }
    );
    assert!((nh_summer.attenuation - 0.05).abs() < 1e-12);
    assert!(nh_summer.attenuation < SUNNY_TRANSMISSION_THRESHOLD);
    assert!(!nh_summer.sunny);
    assert!(
        !nh_summer
            .limitations
            .iter()
            .any(|l| l.detail().contains("Konarska et al. 2014"))
    );

    // Winter Jan 15 12:00 UTC (leaf-off -> 0.55 >= 0.5 -> sunny, Konarska 2014 bare-crown limitation).
    let nh_winter = point_sun_visibility(
        &nh_scene,
        &nh_obs,
        When::Timestamp(utc_ms(2024, 1, 15, 12, 0, 0)),
        None,
    )
    .unwrap();
    assert_eq!(
        nh_winter.occlusion,
        Occlusion::Vegetation {
            obstacle_ids: vec!["nh-oak".to_string()]
        }
    );
    assert!((nh_winter.attenuation - LEAF_OFF_TRANSMISSION).abs() < 1e-12);
    assert!(nh_winter.sunny);
    assert!(
        nh_winter
            .limitations
            .iter()
            .any(|l| l.detail().contains("Konarska et al. 2014")
                && l.detail().contains("[121, 305)"))
    );

    // 2. Southern Hemisphere (-34° S, 0° E): canopy NORTH of observer, wrapped window [305, 121).
    let sh_origin = SceneOrigin {
        lon: 0.0,
        lat: -34.0,
    };
    let sh_window = PhenologyWindow {
        leaf_on_start: 305,
        leaf_on_end: 121,
    };
    let sh_scene = Scene {
        origin: sh_origin,
        buildings: Vec::new(),
        vegetation: vec![VegetationObstacle {
            id: "sh-elm".to_string(),
            geometry: Geometry::Polygon(vec![enu_rect_ring_deg(sh_origin, -30.0, 30.0, 1.0, 30.0)]),
            base_height: 0.0,
            top_height: 35.0,
            transmission: Transmission { direct: 0.05 },
            phenology: Some(sh_window),
            source: Source {
                provider: "reference-fixture".to_string(),
                source_id: "sh-elm".to_string(),
            },
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        }],
        terrain: None,
    };
    let sh_obs = Observer::ground(sh_origin.lon, sh_origin.lat, 1.5);

    // Austral summer Jan 15 12:00 UTC: DOY 15 is inside wrapped [305, 121) -> leaf-on (0.05 -> shaded).
    let sh_jan = point_sun_visibility(
        &sh_scene,
        &sh_obs,
        When::Timestamp(utc_ms(2024, 1, 15, 12, 0, 0)),
        None,
    )
    .unwrap();
    assert_eq!(
        sh_jan.occlusion,
        Occlusion::Vegetation {
            obstacle_ids: vec!["sh-elm".to_string()]
        }
    );
    assert!((sh_jan.attenuation - 0.05).abs() < 1e-12);
    assert!(!sh_jan.sunny);
    assert!(
        !sh_jan
            .limitations
            .iter()
            .any(|l| l.detail().contains("Konarska et al. 2014"))
    );

    // Austral winter Jul 15 12:00 UTC: DOY 197 is outside wrapped [305, 121) -> leaf-off (0.55 -> sunny).
    let sh_jul = point_sun_visibility(
        &sh_scene,
        &sh_obs,
        When::Timestamp(utc_ms(2024, 7, 15, 12, 0, 0)),
        None,
    )
    .unwrap();
    assert_eq!(
        sh_jul.occlusion,
        Occlusion::Vegetation {
            obstacle_ids: vec!["sh-elm".to_string()]
        }
    );
    assert!((sh_jul.attenuation - LEAF_OFF_TRANSMISSION).abs() < 1e-12);
    assert!(sh_jul.sunny);
    assert!(
        sh_jul
            .limitations
            .iter()
            .any(|l| l.detail().contains("Konarska et al. 2014")
                && l.detail().contains("[305, 121)"))
    );

    // 3. Empty window `[150, 150)` is leaf-off all year (every day 1..=366).
    let empty_win = PhenologyWindow {
        leaf_on_start: 150,
        leaf_on_end: 150,
    };
    for doy in 1..=366 {
        assert!(
            !is_leaf_on_day(empty_win, doy),
            "empty phenology [150, 150) must be leaf-off on DOY {doy}"
        );
    }
    let mut empty_win_scene = nh_scene.clone();
    empty_win_scene.vegetation[0].phenology = Some(empty_win);
    let empty_summer = point_sun_visibility(
        &empty_win_scene,
        &nh_obs,
        When::Timestamp(utc_ms(2024, 5, 29, 12, 0, 0)), // DOY 150 in leap year 2024
        None,
    )
    .unwrap();
    assert!((empty_summer.attenuation - LEAF_OFF_TRANSMISSION).abs() < 1e-12);
    assert!(empty_summer.sunny);
    assert!(
        empty_summer
            .limitations
            .iter()
            .any(|l| l.detail().contains("[150, 150)"))
    );

    // 4. `When::Angles` calendar-free evaluation falls back to leaf-on transmission and records limitation.
    let angle_only = point_sun_visibility(
        &nh_scene,
        &nh_obs,
        When::Angles(SunAngles {
            altitude_rad: 45.0 * DEG,
            azimuth_rad: PI,
        }),
        None,
    )
    .unwrap();
    assert!((angle_only.attenuation - 0.05).abs() < 1e-12);
    assert!(!angle_only.sunny);
    assert!(
        angle_only
            .limitations
            .iter()
            .any(|l| l.detail().contains("sun angles carry no calendar date")
                && l.detail().contains("[121, 305)"))
    );
}

// ---------------------------------------------------------------------------
// REF-12 — metamorphic & property invariants
// ---------------------------------------------------------------------------

#[test]
fn ref12_shadow_visibility_duality_across_24_azimuths_and_4_altitudes() {
    let origin = SceneOrigin {
        lon: 11.58,
        lat: 48.14,
    };
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    // Asymmetric building so every azimuth produces a distinct projected shadow footprint.
    let scene = Scene {
        origin,
        buildings: vec![square_building(
            origin,
            "prism",
            2.0,
            -1.5,
            6.0,
            10.0,
            0.0,
            HeightQuality::Surveyed,
        )],
        vegetation: Vec::new(),
        terrain: None,
    };

    // Sample grid covering inside footprint, near-shadow zone, and far-lit zone on u = plane_height = 0.
    let coords = [-28.0, -18.0, -11.0, -6.5, -2.0, 2.0, 5.5, 11.0, 18.0, 28.0];
    let guard_m = 1e-3; // 1 mm edge-grazing guard (> ENU round-trip ULP and EPS_LENGTH)

    for az_step in 0..24 {
        let azimuth_rad = (f64::from(az_step) * 15.0) * DEG;
        for alt_deg in [15.0, 30.0, 45.0, 60.0] {
            let sun = SunAngles {
                altitude_rad: alt_deg * DEG,
                azimuth_rad,
            };
            let proj = projected_shadows(&scene, When::Angles(sun), Some(0.0), None, None)
                .expect("shadow projection");
            assert_eq!(proj.shadows.len(), 1);
            let poly_shadow = &proj.shadows[0].shadow;

            let mut shaded_checked = 0usize;
            let mut lit_checked = 0usize;

            for &e in &coords {
                for &n in &coords {
                    let pt = Vec2 { e, n };
                    let in_shadow = point_in_projected_shadow(poly_shadow, pt);

                    // Skip points within 1 mm of a grazing shadow boundary edge.
                    let stable = [
                        Vec2 { e: e + guard_m, n },
                        Vec2 { e: e - guard_m, n },
                        Vec2 { e, n: n + guard_m },
                        Vec2 { e, n: n - guard_m },
                    ]
                    .into_iter()
                    .all(|q| point_in_projected_shadow(poly_shadow, q) == in_shadow);
                    if !stable {
                        continue;
                    }

                    let ll = enu_to_lon_lat(origin_ll, pt);
                    let vis = point_sun_visibility(
                        &scene,
                        &Observer::ground(ll.lon, ll.lat, 0.0),
                        When::Angles(sun),
                        None,
                    )
                    .expect("visibility");

                    let hit_building = matches!(vis.occlusion, Occlusion::Building { .. });
                    assert_eq!(
                        in_shadow,
                        hit_building,
                        "shadow-visibility duality violated at az={}°, alt={}°, pt=({e}, {n}): shadow={in_shadow}, vis={:?}",
                        az_step * 15,
                        alt_deg,
                        vis.occlusion
                    );
                    assert_eq!(in_shadow, !vis.sunny);

                    if in_shadow {
                        shaded_checked += 1;
                    } else {
                        lit_checked += 1;
                    }
                }
            }

            assert!(
                shaded_checked > 0 && lit_checked > 0,
                "expected both shaded and lit non-grazing points at az={}°, alt={}°",
                az_step * 15,
                alt_deg
            );
        }
    }
}

#[test]
fn ref12_shadow_extent_strictly_decreases_as_solar_altitude_increases() {
    let origin = SceneOrigin {
        lon: 11.58,
        lat: 48.14,
    };
    let half_size = 5.0;
    let roof_height = 12.0;
    let scene = Scene {
        origin,
        buildings: vec![square_building(
            origin,
            "tower",
            0.0,
            0.0,
            half_size,
            roof_height,
            0.0,
            HeightQuality::Surveyed,
        )],
        vegetation: Vec::new(),
        terrain: None,
    };

    let altitudes_deg = [15.0, 30.0, 45.0, 60.0, 75.0];
    let mut prev_north_reach = f64::INFINITY;
    let mut prev_radial_extent = f64::INFINITY;

    for alt_deg in altitudes_deg {
        let alt_rad = alt_deg * DEG;
        let south_proj = projected_shadows(
            &scene,
            When::Angles(SunAngles {
                altitude_rad: alt_rad,
                azimuth_rad: PI,
            }),
            None,
            None,
            None,
        )
        .unwrap();
        let north_reach = max_shadow_n(&south_proj) - half_size;
        let expected_reach = roof_height / alt_rad.tan();
        assert!((north_reach - expected_reach).abs() < TOL_M);
        assert!(
            north_reach < prev_north_reach && north_reach > 0.0,
            "shadow reach at {alt_deg}° ({north_reach}) must be strictly < previous ({prev_north_reach})"
        );
        prev_north_reach = north_reach;

        // Also check oblique azimuth (225 deg SW -> NE shadow) max radial distance from origin.
        let oblique_proj = projected_shadows(
            &scene,
            When::Angles(SunAngles {
                altitude_rad: alt_rad,
                azimuth_rad: 225.0 * DEG,
            }),
            None,
            None,
            None,
        )
        .unwrap();
        let max_r = match &oblique_proj.shadows[0].shadow {
            PrismShadow::Shadow { pieces } => pieces
                .iter()
                .flat_map(|p| p.outer.iter())
                .map(|v| (v.e * v.e + v.n * v.n).sqrt())
                .fold(0.0_f64, f64::max),
            other => panic!("expected shadow pieces, got {other:?}"),
        };
        assert!(
            max_r < prev_radial_extent && max_r > 0.0,
            "oblique radial extent at {alt_deg}° ({max_r}) must be strictly < previous ({prev_radial_extent})"
        );
        prev_radial_extent = max_r;
    }
}

#[test]
fn ref12_conflation_permutation_invariance_across_mixed_three_provider_batch() {
    // Group A: 3-way merge across CityJSON (authoritative LoD), Overture (explicit + cross-ref), and OSM (levels).
    let mut cj_a = dq_candidate("cityjson", "lod-a", dq_rect(0.0, 0.0, 18.0, 12.0));
    cj_a.footprint_quality = dq_quality(DataQualityLevel::Authoritative, "cityjson", "lod-a");
    cj_a.height = Some(dq_height(
        16.0,
        HeightMethod::AuthoritativeLod,
        "cityjson",
        "lod-a",
    ));

    let mut ov_a = dq_candidate("overture", "gers-a", dq_rect(0.4, 0.3, 18.3, 12.2));
    ov_a.height = Some(dq_height(
        15.5,
        HeightMethod::ExplicitTag,
        "overture",
        "gers-a",
    ));
    ov_a.cross_refs.push(CrossRef {
        provider: "osm".to_string(),
        source_id: "way/1001".to_string(),
    });

    let mut osm_a = dq_candidate("osm", "way/1001", dq_rect(1.2, 1.0, 19.2, 13.0));
    osm_a.height = Some(dq_height(12.0, HeightMethod::Levels, "osm", "way/1001"));

    // Group B: 2-way geometry merge with same-rank height conflict (Overture 24 m vs OSM 11 m).
    let mut ov_b = dq_candidate("overture", "gers-b", dq_rect(40.0, 0.0, 56.0, 14.0));
    ov_b.height = Some(dq_height(
        24.0,
        HeightMethod::ExplicitTag,
        "overture",
        "gers-b",
    ));

    let mut osm_b = dq_candidate("osm", "way/1002", dq_rect(40.2, 0.1, 56.1, 14.1));
    osm_b.height = Some(dq_height(
        11.0,
        HeightMethod::ExplicitTag,
        "osm",
        "way/1002",
    ));

    // Group C: adjacent terraced OSM building with no stated height (fallback 8 m, must not merge with Group B).
    let osm_c = dq_candidate("osm", "way/1003", dq_rect(56.1, 0.0, 68.0, 14.0));

    // Group D: standalone CityJSON building.
    let mut cj_d = dq_candidate("cityjson", "lod-d", dq_rect(0.0, 40.0, 15.0, 55.0));
    cj_d.height = Some(dq_height(
        9.0,
        HeightMethod::AuthoritativeLod,
        "cityjson",
        "lod-d",
    ));

    let batch = vec![cj_a, ov_a, osm_a, ov_b, osm_b, osm_c, cj_d];
    let n = batch.len(); // 7 (prime, so every stride 1..=6 generates a full permutation!)
    let opts = ConflateOptions::default();
    let baseline = conflate_buildings(DQ_ORIGIN, &batch, &opts);
    assert_eq!(baseline.buildings.len(), 4);
    assert!(baseline.metrics.conflicts >= 2);

    // Test every modular prime-stride & offset permutation (`6 * 7 = 42` deterministic permutations) plus reversal.
    for stride in 1..n {
        for offset in 0..n {
            let perm: Vec<_> = (0..n)
                .map(|k| batch[(offset + k * stride) % n].clone())
                .collect();
            let res = conflate_buildings(DQ_ORIGIN, &perm, &opts);
            assert_eq!(
                res, baseline,
                "conflate_buildings violated permutation invariance for stride={stride}, offset={offset}"
            );
        }
    }

    let mut reversed = batch;
    reversed.reverse();
    assert_eq!(conflate_buildings(DQ_ORIGIN, &reversed, &opts), baseline);
}

#[test]
fn ref12_annual_seasonal_reversal_plus_48n_vs_minus_48s() {
    let eval_at_lat = |lat: f64| {
        let origin = SceneOrigin { lon: 0.0, lat };
        let scene = empty_scene(origin);
        annual_exposure(
            &scene,
            &AnnualExposureRequest {
                observer: Observer::ground(origin.lon, origin.lat, 0.0),
                year: 2024,
                interval_minutes: 5.0,
                mode: AnnualSamplingMode::MonthlyRepresentative,
            },
            None,
        )
        .expect("annual exposure")
    };

    let nh = eval_at_lat(48.0);
    let nh_cd = &nh.cardinal_days;
    assert!(
        nh_cd.summer_solstice.direct_sun_hours > nh_cd.spring_equinox.direct_sun_hours
            && nh_cd.spring_equinox.direct_sun_hours > nh_cd.winter_solstice.direct_sun_hours,
        "+48° N sun hours must satisfy Jun 21 ({}) > Mar 20 ({}) > Dec 21 ({})",
        nh_cd.summer_solstice.direct_sun_hours,
        nh_cd.spring_equinox.direct_sun_hours,
        nh_cd.winter_solstice.direct_sun_hours
    );
    assert!(
        nh_cd.summer_solstice.direct_irradiation_wh_per_m2
            > nh_cd.spring_equinox.direct_irradiation_wh_per_m2
            && nh_cd.spring_equinox.direct_irradiation_wh_per_m2
                > nh_cd.winter_solstice.direct_irradiation_wh_per_m2
    );

    let sh = eval_at_lat(-48.0);
    let sh_cd = &sh.cardinal_days;
    assert!(
        sh_cd.winter_solstice.direct_sun_hours > sh_cd.spring_equinox.direct_sun_hours
            && sh_cd.spring_equinox.direct_sun_hours > sh_cd.summer_solstice.direct_sun_hours,
        "-48° S sun hours must satisfy Dec 21 ({}) > Mar 20 ({}) > Jun 21 ({})",
        sh_cd.winter_solstice.direct_sun_hours,
        sh_cd.spring_equinox.direct_sun_hours,
        sh_cd.summer_solstice.direct_sun_hours
    );
    assert!(
        sh_cd.winter_solstice.direct_irradiation_wh_per_m2
            > sh_cd.spring_equinox.direct_irradiation_wh_per_m2
            && sh_cd.spring_equinox.direct_irradiation_wh_per_m2
                > sh_cd.summer_solstice.direct_irradiation_wh_per_m2
    );
}

#[test]
fn ref12_import_provider_json_upgrades_8m_fallback_osm_with_overture_and_cityjson() {
    let clock = ZeroClock;
    let fallback_origin = SceneOrigin { lon: 0.0, lat: 0.0 };

    // 1. Import an OSM Overpass document whose building has no height tag -> 8 m fallback.
    let osm_json = json!({
        "elements": [
            { "type": "node", "id": 1, "lon": 11.5756, "lat": 48.1372 },
            { "type": "node", "id": 2, "lon": 11.5758, "lat": 48.1372 },
            { "type": "node", "id": 3, "lon": 11.5758, "lat": 48.1374 },
            { "type": "node", "id": 4, "lon": 11.5756, "lat": 48.1374 },
            { "type": "way", "id": 500, "nodes": [1, 2, 3, 4, 1], "tags": { "building": "yes" } }
        ]
    })
    .to_string();

    let osm_loaded =
        import_provider_json(&osm_json, fallback_origin, None, &clock).expect("import OSM");
    assert_eq!(osm_loaded.building_count, 1);
    assert_eq!(osm_loaded.scene.buildings[0].roof_height, 8.0);
    assert_eq!(
        osm_loaded.scene.buildings[0].height_method,
        Some(HeightMethod::FallbackConstant)
    );
    assert_eq!(
        osm_loaded.scene.buildings[0].height_quality,
        HeightQuality::Default
    );

    // 2. Import Overture FeatureCollection with explicit 22.5 m height -> upgrades fallback 8 m to 22.5 m.
    let overture_json = json!({
        "type": "FeatureCollection",
        "features": [{
            "type": "Feature",
            "id": "gers-500",
            "geometry": {
                "type": "Polygon",
                "coordinates": [[
                    [11.5756, 48.1372],
                    [11.5758, 48.1372],
                    [11.5758, 48.1374],
                    [11.5756, 48.1374],
                    [11.5756, 48.1372]
                ]]
            },
            "properties": {
                "height": 22.5,
                "sources": [{ "dataset": "OpenStreetMap", "record_id": "w500" }]
            }
        }]
    })
    .to_string();

    let merged_overture =
        import_provider_json(&overture_json, fallback_origin, Some(&osm_loaded), &clock)
            .expect("import Overture onto OSM");
    assert_eq!(merged_overture.building_count, 1);
    let b_ov = &merged_overture.scene.buildings[0];
    assert_eq!(b_ov.roof_height, 22.5);
    assert_eq!(b_ov.height_method, Some(HeightMethod::ExplicitTag));
    assert_eq!(b_ov.height_quality, HeightQuality::Explicit);
    assert_eq!(
        b_ov.merged_from,
        Some(vec![
            DataSourceRef::new("osm", Some("way/500".to_string())),
            DataSourceRef {
                provider: "overture".to_string(),
                source_id: Some("gers-500".to_string()),
                dataset: Some("buildings".to_string()),
                version: None,
            },
        ])
    );

    // 3. Import CityJSON LoD 2 document with 24.0 m height onto the 8 m fallback OSM scene -> upgrades to Surveyed / AuthoritativeLod.
    let cityjson_text = json!({
        "type": "CityJSON",
        "version": "1.1",
        "CityObjects": {
            "lod2-500": {
                "type": "Building",
                "geometry": [{
                    "type": "Solid",
                    "lod": "2",
                    "boundaries": [[
                        [[0, 1, 2, 3]],
                        [[0, 1, 5, 4]],
                        [[1, 2, 6, 5]],
                        [[2, 3, 7, 6]],
                        [[3, 0, 4, 7]],
                        [[4, 5, 6, 7]]
                    ]]
                }]
            }
        },
        "vertices": [
            [0, 0, 0], [2, 0, 0], [2, 2, 0], [0, 2, 0],
            [0, 0, 24], [2, 0, 24], [2, 2, 24], [0, 2, 24]
        ],
        "transform": {
            "scale": [0.0001, 0.0001, 1.0],
            "translate": [11.5756, 48.1372, 0.0]
        }
    })
    .to_string();

    let merged_cj =
        import_provider_json(&cityjson_text, fallback_origin, Some(&osm_loaded), &clock)
            .expect("import CityJSON onto OSM");
    assert_eq!(merged_cj.building_count, 1);
    let b_cj = &merged_cj.scene.buildings[0];
    assert_eq!(b_cj.roof_height, 24.0);
    assert_eq!(b_cj.height_method, Some(HeightMethod::AuthoritativeLod));
    assert_eq!(b_cj.height_quality, HeightQuality::Surveyed);

    // 4. Reverse import order (`Overture -> OSM` and `CityJSON -> OSM`) yields identical conflated buildings & metrics.
    let ov_loaded = import_provider_json(&overture_json, fallback_origin, None, &clock)
        .expect("import Overture");
    let rev_overture = import_provider_json(&osm_json, fallback_origin, Some(&ov_loaded), &clock)
        .expect("import OSM onto Overture");
    assert_eq!(
        merged_overture.scene.buildings,
        rev_overture.scene.buildings
    );
    assert_eq!(merged_overture.metrics, rev_overture.metrics);

    let cj_loaded = import_provider_json(&cityjson_text, fallback_origin, None, &clock)
        .expect("import CityJSON");
    let rev_cj = import_provider_json(&osm_json, fallback_origin, Some(&cj_loaded), &clock)
        .expect("import OSM onto CityJSON");
    assert_eq!(merged_cj.scene.buildings, rev_cj.scene.buildings);
    assert_eq!(merged_cj.metrics, rev_cj.metrics);
}
