//! Phase 5–7 scientific reference scenes (`REF-13..REF-16`):
//! - `REF-13`: 6th-order Krüger UTM/ETRS89 CityJSON reprojection & 3D LoD2 pitched-roof ray-shadow duality.
//! - `REF-14`: Sloped-DEM terrain-draped shadow projection `d = H / (1 ± m)` & 3D visibility duality.
//! - `REF-15`: Hemispherical Sky View Factor (`SVF`), Hay-Davies anisotropic `GTI`, & NREL PVWatts v5 yield.
//! - `REF-16`: 2D spatial solar & GTI grid, CPU-vs-WGSL/GPU `f32` parity verification, & automatic CPU fallback.

use crate::fixtures::{block_on_ready, enu_rect_ring_deg, max_shadow_n, square_building, utc_ms};
use opensun_analysis::{
    AnalysisBBox, ComputeBackend, EmulatorGpuExecutor, GpuGridBuffers, GpuGridExecutor,
    GpuGridRawOutput, SpatialGridAnalysisRequest, ZeroClock, analyze_spatial_grid, bbox_around,
    import_provider_json,
};
use opensun_data_model::{
    Geometry, HeightQuality, PhenologyWindow, Scene, SceneOrigin, Source, Transmission,
    VegetationObstacle,
};
use opensun_geometry::{
    LonLatDeg, Vec2, enu_to_lon_lat, lon_lat_to_enu, point_in_projected_shadow,
};
use opensun_provider_cityjson::{CrsSpec, lon_lat_to_utm, utm_to_lon_lat};
use opensun_shadow_cpu::{
    AnnualExposureRequest, AnnualSamplingMode, Observer, Occlusion, ProjectedShadowsOptions,
    SkyViewOptions, SunAngles, TerrainInput, When, annual_exposure, point_sun_visibility,
    projected_shadows_with_options, sky_view_factor,
};
use opensun_solar::SurfaceOrientation;
use opensun_terrain::{
    DemTile, ElevationGrid, Tile, lon_lat_to_tile, tile_key, tile_pixel_to_lon_lat,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

const DEG: f64 = PI / 180.0;

// ---------------------------------------------------------------------------
// REF-13 — Krüger UTM/ETRS89 CityJSON reprojection & 3D LoD2 pitched-roof duality
// ---------------------------------------------------------------------------

#[test]
fn ref13_kruger_utm_etrs89_reprojection_and_lod2_3d_pitched_roof_duality() {
    // 1. Sub-millimetre geodetic round-trip across ETRS89 & WGS84 North/South UTM zones.
    let control_points = [
        (
            11.5756,
            48.1372,
            CrsSpec::Etrs89Utm {
                epsg: 25832,
                zone: 32,
            },
        ),
        (
            13.3777,
            52.5163,
            CrsSpec::Etrs89Utm {
                epsg: 25833,
                zone: 33,
            },
        ),
        (
            2.3522,
            48.8566,
            CrsSpec::Wgs84Utm {
                epsg: 32631,
                zone: 31,
                north: true,
            },
        ),
        (
            151.2093,
            -33.8688,
            CrsSpec::Wgs84Utm {
                epsg: 32756,
                zone: 56,
                north: false,
            },
        ),
        (
            -78.4678,
            -0.1807,
            CrsSpec::Wgs84Utm {
                epsg: 32717,
                zone: 17,
                north: false,
            },
        ),
    ];

    for (lon, lat, crs) in control_points {
        let (e, n) = lon_lat_to_utm(lon, lat, crs).expect("forward UTM");
        assert!((100_000.0..=900_000.0).contains(&e));
        assert!((0.0..=10_000_000.0).contains(&n));
        let (lon_back, lat_back) = utm_to_lon_lat(e, n, crs).expect("inverse UTM");
        let delta_enu = lon_lat_to_enu(
            LonLatDeg { lon, lat },
            LonLatDeg {
                lon: lon_back,
                lat: lat_back,
            },
        );
        let dist_m = (delta_enu.e.powi(2) + delta_enu.n.powi(2)).sqrt();
        assert!(
            dist_m < 1e-4,
            "Krüger round-trip error {dist_m} m >= 0.1 mm at ({lon}, {lat}) in {crs:?}"
        );
    }

    // 2. Import an EPSG:25832 (ETRS89 / UTM 32N) Munich LoD2 gabled building (10 m x 10 m,
    //    eaves = 3 m, E-W ridge at n = 0 with ridge height = 9 m).
    let munich = SceneOrigin {
        lon: 11.5756,
        lat: 48.1372,
    };
    let munich_ll = LonLatDeg {
        lon: munich.lon,
        lat: munich.lat,
    };
    let crs_25832 = CrsSpec::Etrs89Utm {
        epsg: 25832,
        zone: 32,
    };
    let utm_at = |de: f64, dn: f64, z: f64| -> [f64; 3] {
        let ll = enu_to_lon_lat(munich_ll, Vec2 { e: de, n: dn });
        let (ue, un) = lon_lat_to_utm(ll.lon, ll.lat, crs_25832).unwrap();
        [ue, un, z]
    };

    let vertices = vec![
        utm_at(-5.0, -5.0, 520.0), // 0: SW ground
        utm_at(5.0, -5.0, 520.0),  // 1: SE ground
        utm_at(5.0, 5.0, 520.0),   // 2: NE ground
        utm_at(-5.0, 5.0, 520.0),  // 3: NW ground
        utm_at(-5.0, -5.0, 523.0), // 4: SW eaves (3 m)
        utm_at(5.0, -5.0, 523.0),  // 5: SE eaves (3 m)
        utm_at(5.0, 5.0, 523.0),   // 6: NE eaves (3 m)
        utm_at(-5.0, 5.0, 523.0),  // 7: NW eaves (3 m)
        utm_at(5.0, 0.0, 529.0),   // 8: E ridge (9 m)
        utm_at(-5.0, 0.0, 529.0),  // 9: W ridge (9 m)
    ];

    let cityjson_25832 = json!({
        "type": "CityJSON",
        "version": "1.1",
        "metadata": {
            "datasetTitle": "Munich LoD2 ETRS89",
            "referenceSystem": "https://www.opengis.net/def/crs/EPSG/0/25832"
        },
        "vertices": vertices,
        "CityObjects": {
            "gable-1": {
                "type": "Building",
                "attributes": { "roofType": "gabled" },
                "geometry": [{
                    "type": "Solid",
                    "lod": "2.2",
                    "boundaries": [[
                        [[0, 1, 2, 3]],
                        [[0, 1, 5, 4]],
                        [[1, 2, 6, 5]],
                        [[2, 3, 7, 6]],
                        [[3, 0, 4, 7]],
                        [[4, 5, 8, 9]],
                        [[6, 7, 9, 8]]
                    ]],
                    "semantics": {
                        "surfaces": [
                            { "type": "GroundSurface" },
                            { "type": "WallSurface" },
                            { "type": "RoofSurface" }
                        ],
                        "values": [[0, 1, 1, 1, 1, 2, 2]]
                    }
                }]
            }
        }
    })
    .to_string();

    let loaded =
        import_provider_json(&cityjson_25832, munich, None, &ZeroClock).expect("import EPSG:25832");
    assert_eq!(loaded.building_count, 1);
    let b = &loaded.scene.buildings[0];
    assert!(
        (b.roof_height - 3.0).abs() < 1e-6,
        "eaves height must be 3.0 m"
    );
    let roof = b.roof.as_ref().expect("roof metadata");
    assert!((roof.ridge_height.unwrap() - 9.0).abs() < 1e-6);
    assert_eq!(
        roof.faces_3d.len(),
        2,
        "must retain 2 surveyed 3D roof surfaces"
    );
    assert!(
        b.quality
            .as_ref()
            .unwrap()
            .footprint
            .assumptions
            .iter()
            .any(|a| a.contains("EPSG:25832"))
    );

    // 3. 3D ridge casts shadow to n = 9.0 m at 45° south sun (exceeding flat-eaves reach 5 + 3 = 8.0 m!),
    //    and obeys 3D shadow-visibility duality across 12 azimuths.
    let sun_45_s = SunAngles {
        altitude_rad: FRAC_PI_4,
        azimuth_rad: PI,
    };
    let proj_s = projected_shadows_with_options(
        &loaded.scene,
        When::Angles(sun_45_s),
        ProjectedShadowsOptions::default(),
    )
    .unwrap();
    let shadow_origin_ll = LonLatDeg {
        lon: loaded.scene.origin.lon,
        lat: loaded.scene.origin.lat,
    };
    let building_center_in_scene = lon_lat_to_enu(shadow_origin_ll, munich_ll);
    let north_reach_from_center = max_shadow_n(&proj_s) - building_center_in_scene.n;
    assert!(
        (north_reach_from_center - 9.0).abs() < 2e-2,
        "expected 9.0 m 3D ridge shadow reach from center, got {north_reach_from_center}"
    );

    // Point at (0, +8.5 m) north of building center: would be LIT under flat-eaves (8.0 m),
    // MUST be SHADED by the 9.0 m 3D pitched ridge!
    let pt_8_5 = enu_to_lon_lat(munich_ll, Vec2 { e: 0.0, n: 8.5 });
    let vis_8_5 = point_sun_visibility(
        &loaded.scene,
        &Observer::ground(pt_8_5.lon, pt_8_5.lat, 0.0),
        When::Angles(sun_45_s),
        None,
    )
    .unwrap();
    assert!(!vis_8_5.sunny);
    assert!(matches!(vis_8_5.occlusion, Occlusion::Building { .. }));

    // Shadow-visibility duality across 12 azimuths around the 3D gabled building.
    let sample_pts = [-12.0, -7.0, 0.0, 7.0, 12.0];
    for az_idx in 0..12 {
        let sun = SunAngles {
            altitude_rad: 40.0 * DEG,
            azimuth_rad: (f64::from(az_idx) * 30.0) * DEG,
        };
        let proj = projected_shadows_with_options(
            &loaded.scene,
            When::Angles(sun),
            ProjectedShadowsOptions::default(),
        )
        .unwrap();
        let poly = &proj.shadows[0].shadow;
        for &de in &sample_pts {
            for &dn in &sample_pts {
                let p_scene = Vec2 {
                    e: building_center_in_scene.e + de,
                    n: building_center_in_scene.n + dn,
                };
                let in_sh = point_in_projected_shadow(poly, p_scene);
                let stable = [
                    Vec2 {
                        e: p_scene.e + 0.05,
                        n: p_scene.n,
                    },
                    Vec2 {
                        e: p_scene.e - 0.05,
                        n: p_scene.n,
                    },
                    Vec2 {
                        e: p_scene.e,
                        n: p_scene.n + 0.05,
                    },
                    Vec2 {
                        e: p_scene.e,
                        n: p_scene.n - 0.05,
                    },
                ]
                .into_iter()
                .all(|q| point_in_projected_shadow(poly, q) == in_sh);
                if !stable {
                    continue;
                }
                let ll = enu_to_lon_lat(shadow_origin_ll, p_scene);
                let v = point_sun_visibility(
                    &loaded.scene,
                    &Observer::ground(ll.lon, ll.lat, 0.0),
                    When::Angles(sun),
                    None,
                )
                .unwrap();
                assert_eq!(
                    in_sh,
                    !v.sunny,
                    "3D roof shadow-visibility mismatch at az={}°, ({de}, {dn})",
                    az_idx * 30
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// REF-14 — sloped-DEM terrain-draped shadow projection & visibility duality
// ---------------------------------------------------------------------------

fn build_sloped_dem(origin: SceneOrigin, grade_north: f64) -> ElevationGrid {
    const ZOOM: u32 = 15;
    const TILE_SIZE: u32 = 64;
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    let home = lon_lat_to_tile(origin.lon, origin.lat, ZOOM);
    let mut tiles = BTreeMap::new();
    for dx in -1..=1 {
        for dy in -1..=1 {
            let tile = Tile {
                z: ZOOM,
                x: home.x + dx,
                y: home.y + dy,
            };
            let mut heights = vec![0.0_f32; (TILE_SIZE * TILE_SIZE) as usize];
            for py in 0..TILE_SIZE {
                for px in 0..TILE_SIZE {
                    let ll = tile_pixel_to_lon_lat(tile, px, py, TILE_SIZE);
                    let enu = lon_lat_to_enu(origin_ll, ll);
                    // Pure linear inclined plane `200 m + grade_north * n` (exact under bilinear DEM sampling).
                    let z = 200.0 + grade_north * enu.n;
                    heights[(py * TILE_SIZE + px) as usize] = z as f32;
                }
            }
            tiles.insert(
                tile_key(tile.x, tile.y),
                DemTile {
                    width: TILE_SIZE,
                    height: TILE_SIZE,
                    heights,
                },
            );
        }
    }
    ElevationGrid {
        zoom: ZOOM,
        tile_size: TILE_SIZE,
        tiles,
    }
}

#[test]
fn ref14_sloped_dem_draped_shadows_match_analytic_grade_and_visibility_duality() {
    let origin = SceneOrigin {
        lon: 11.58,
        lat: 48.14,
    };
    // Building [-5..0] in n with ring[0] anchor at (-5, 0) where DEM elevation is exactly 200.0 m,
    // and roof_height = 10.0 m (top at u = 210.0 m).
    let mut bldg = square_building(
        origin,
        "wall-10m",
        0.0,
        -2.5,
        2.5,
        10.0,
        0.0,
        HeightQuality::Surveyed,
    );
    bldg.footprint = opensun_data_model::Footprint::Polygon(vec![enu_rect_ring_deg(
        origin, -5.0, 5.0, 0.0, -5.0,
    )]);
    let scene = Scene {
        origin,
        buildings: vec![bldg],
        vegetation: Vec::new(),
        terrain: None,
    };
    let sun_45_s = When::Angles(SunAngles {
        altitude_rad: FRAC_PI_4,
        azimuth_rad: PI,
    });

    // 1. 25% upslope north of n = 0 (`grade = +0.25`): analytic shadow reach d = 10 / (1 + 0.25) = 8.0 m.
    let up_terrain = TerrainInput::new(build_sloped_dem(origin, 0.25));
    let up_draped = projected_shadows_with_options(
        &scene,
        sun_45_s,
        ProjectedShadowsOptions {
            plane_height: None,
            terrain: Some(&up_terrain),
            at: None,
            drape_on_terrain: true,
        },
    )
    .unwrap();
    let up_reach = max_shadow_n(&up_draped);
    assert!(
        (up_reach - 8.0).abs() < 2e-2,
        "expected upslope draped reach 8.00 m, got {up_reach}"
    );
    assert!(
        !up_draped
            .limitations
            .iter()
            .any(|l| l.detail().contains("projected onto one flat plane")),
        "draped shadow within DEM coverage must not emit flat-plane limitation"
    );

    // Visibility duality on upslope: n = 7.4 m is shaded; n = 8.6 m is sunny (whereas flat plane claimed 8.6 m shaded!).
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    let p_in = enu_to_lon_lat(origin_ll, Vec2 { e: 0.0, n: 7.4 });
    let p_out = enu_to_lon_lat(origin_ll, Vec2 { e: 0.0, n: 8.6 });
    assert!(
        !point_sun_visibility(
            &scene,
            &Observer::ground(p_in.lon, p_in.lat, 0.0),
            sun_45_s,
            Some(&up_terrain)
        )
        .unwrap()
        .sunny
    );
    assert!(
        point_sun_visibility(
            &scene,
            &Observer::ground(p_out.lon, p_out.lat, 0.0),
            sun_45_s,
            Some(&up_terrain)
        )
        .unwrap()
        .sunny
    );

    // 2. 25% downslope north of n = 0 (`grade = -0.25`): analytic shadow reach d = 10 / (1 - 0.25) = 13.333333 m.
    let down_terrain = TerrainInput::new(build_sloped_dem(origin, -0.25));
    let down_draped = projected_shadows_with_options(
        &scene,
        sun_45_s,
        ProjectedShadowsOptions {
            plane_height: None,
            terrain: Some(&down_terrain),
            at: None,
            drape_on_terrain: true,
        },
    )
    .unwrap();
    let down_reach = max_shadow_n(&down_draped);
    assert!(
        (down_reach - (10.0 / 0.75)).abs() < 3e-2,
        "expected downslope draped reach 13.333 m, got {down_reach}"
    );
    assert!(down_reach > 10.0 && 10.0 > up_reach);
}

// ---------------------------------------------------------------------------
// REF-15 — hemispherical SVF, Hay-Davies GTI, & NREL PVWatts v5 yield
// ---------------------------------------------------------------------------

#[test]
fn ref15_sky_view_factor_hay_davies_gti_and_annual_pvwatts_yield() {
    let origin = SceneOrigin {
        lon: 11.58,
        lat: 48.14,
    };
    let empty = Scene {
        origin,
        buildings: Vec::new(),
        vegetation: Vec::new(),
        terrain: None,
    };

    // 1. Exact analytical empty-sky SVF: horizontal = 1.0, vertical wall = 0.5, 35 deg roof = (1 + cos 35°)/2.
    let svf_h = sky_view_factor(
        &empty,
        &Observer::ground(origin.lon, origin.lat, 1.5),
        None,
        None,
        None,
    )
    .unwrap();
    assert!((svf_h.svf_horizontal - 1.0).abs() < 1e-12);
    assert!((svf_h.svf_surface - 1.0).abs() < 1e-12);

    let north_wall = SurfaceOrientation {
        tilt_rad: FRAC_PI_2,
        azimuth_rad: 0.0,
    };
    let svf_wall = sky_view_factor(
        &empty,
        &Observer {
            lon: origin.lon,
            lat: origin.lat,
            height_above_ground: 1.5,
            surface: Some(north_wall),
            linke_turbidity: None,
        },
        None,
        None,
        None,
    )
    .unwrap();
    assert!((svf_wall.svf_surface - 0.5).abs() < 1e-12);
    assert!((svf_wall.ground_view_factor - 0.5).abs() < 1e-12);

    let roof_35 = SurfaceOrientation {
        tilt_rad: 35.0 * DEG,
        azimuth_rad: PI,
    };
    let svf_35 = sky_view_factor(
        &empty,
        &Observer {
            lon: origin.lon,
            lat: origin.lat,
            height_above_ground: 1.5,
            surface: Some(roof_35),
            linke_turbidity: None,
        },
        None,
        None,
        None,
    )
    .unwrap();
    let expected_35 = 0.5 * (1.0 + (35.0 * DEG).cos());
    assert!((svf_35.svf_surface - expected_35).abs() < 1e-12);

    // 2. Axisymmetric 16-wall polygonal ring of radius R = 20 m, height H = 20 m (horizon angle α_0 = 45°):
    //    analytical horizontal SVF = cos²(45°) = 0.5!
    let mut ring_buildings = Vec::new();
    let n_seg = 16;
    let r_in = 20.0;
    let r_out = 26.0;
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    for k in 0..n_seg {
        let a0 = (f64::from(k) * 2.0 * PI) / (n_seg as f64);
        let a1 = (f64::from(k + 1) * 2.0 * PI) / (n_seg as f64);
        let corners = [
            Vec2 {
                e: r_in * a0.sin(),
                n: r_in * a0.cos(),
            },
            Vec2 {
                e: r_out * a0.sin(),
                n: r_out * a0.cos(),
            },
            Vec2 {
                e: r_out * a1.sin(),
                n: r_out * a1.cos(),
            },
            Vec2 {
                e: r_in * a1.sin(),
                n: r_in * a1.cos(),
            },
        ];
        let mut ring: Vec<Vec<f64>> = corners
            .into_iter()
            .map(|v| {
                let p = enu_to_lon_lat(origin_ll, v);
                vec![p.lon, p.lat]
            })
            .collect();
        ring.push(ring[0].clone());
        let mut b = square_building(
            origin,
            &format!("w-{k}"),
            0.0,
            0.0,
            1.0,
            20.0,
            0.0,
            HeightQuality::Surveyed,
        );
        b.footprint = opensun_data_model::Footprint::Polygon(vec![ring]);
        ring_buildings.push(b);
    }
    let courtyard = Scene {
        origin,
        buildings: ring_buildings,
        vegetation: Vec::new(),
        terrain: None,
    };
    let svf_court = sky_view_factor(
        &courtyard,
        &Observer::ground(origin.lon, origin.lat, 0.0),
        None,
        Some(SkyViewOptions {
            azimuth_divisions: 72,
            altitude_divisions: 18,
        }),
        None,
    )
    .unwrap();
    // 16-gon chord midpoint radius is R * cos(π/16) = 19.616 m -> analytical SVF ≈ 0.49; within 0.025 of cos²(45°)=0.50.
    assert!(
        (svf_court.svf_horizontal - 0.50).abs() < 0.03,
        "expected ~0.50 analytical courtyard SVF, got {}",
        svf_court.svf_horizontal
    );

    // 3. Annual PV specific yield at 48.14° N: 35° tilted South roof > Horizontal > North wall.
    let eval_pv = |surface: Option<SurfaceOrientation>| -> f64 {
        annual_exposure(
            &empty,
            &AnnualExposureRequest {
                observer: Observer {
                    lon: origin.lon,
                    lat: origin.lat,
                    height_above_ground: 2.0,
                    surface,
                    linke_turbidity: Some(3.0),
                },
                year: 2026,
                interval_minutes: 15.0,
                mode: AnnualSamplingMode::MonthlyRepresentative,
            },
            None,
        )
        .unwrap()
        .annual_specific_pv_yield_kwh_per_kwp
    };
    let pv_south_35 = eval_pv(Some(roof_35));
    let pv_horiz = eval_pv(None);
    let pv_north_90 = eval_pv(Some(north_wall));
    assert!(
        pv_south_35 > pv_horiz && pv_horiz > pv_north_90 && pv_north_90 > 50.0,
        "expected South 35° ({pv_south_35}) > Horizontal ({pv_horiz}) > North 90° ({pv_north_90}) > 50 kWh/kWp"
    );
}

// ---------------------------------------------------------------------------
// REF-16 — 2D spatial grid, CPU-vs-WGSL/GPU parity, & automatic CPU fallback
// ---------------------------------------------------------------------------

struct FailingGpuExecutor;
impl GpuGridExecutor for FailingGpuExecutor {
    async fn execute_grid(
        &self,
        _wgsl_source: &str,
        _buffers: &GpuGridBuffers,
    ) -> Result<GpuGridRawOutput, String> {
        Err("simulated WebGPU device lost".to_string())
    }
}

struct CorruptedGpuExecutor;
impl GpuGridExecutor for CorruptedGpuExecutor {
    async fn execute_grid(
        &self,
        _wgsl_source: &str,
        buffers: &GpuGridBuffers,
    ) -> Result<GpuGridRawOutput, String> {
        let n = buffers.cell_count as usize;
        Ok(GpuGridRawOutput {
            direct_sun_hours: vec![24.0_f32; n],
            direct_irradiation_wh_per_m2: vec![99_999.0_f32; n],
        })
    }
}

#[test]
fn ref16_spatial_grid_wgsl_gpu_parity_and_automatic_cpu_fallback() {
    let origin = SceneOrigin {
        lon: 11.5756,
        lat: 48.1372,
    };
    let mut loaded = import_provider_json(r#"{"elements":[]}"#, origin, None, &ZeroClock).unwrap();
    loaded.scene.buildings = vec![square_building(
        origin,
        "tower",
        0.0,
        0.0,
        8.0,
        18.0,
        0.0,
        HeightQuality::Surveyed,
    )];
    loaded.scene.vegetation = vec![VegetationObstacle {
        id: "oak".to_string(),
        geometry: Geometry::Polygon(vec![enu_rect_ring_deg(origin, 15.0, 27.0, -6.0, 6.0)]),
        base_height: 2.0,
        top_height: 11.0,
        transmission: Transmission { direct: 0.2 },
        phenology: Some(PhenologyWindow {
            leaf_on_start: 110,
            leaf_on_end: 300,
        }),
        source: Source {
            provider: "test".to_string(),
            source_id: "oak".to_string(),
        },
        kind: None,
        crown_diameter_metres: None,
        leaf_type: None,
        quality: None,
    }];
    loaded.building_count = 1;
    loaded.vegetation_count = 1;

    let bbox: AnalysisBBox = bbox_around(origin.lon, origin.lat, 45.0);
    let req = SpatialGridAnalysisRequest {
        loaded: &loaded,
        bbox,
        cols: Some(10),
        rows: Some(10),
        observer_height_metres: Some(1.5),
        timestamp: utc_ms(2026, 6, 21, 12, 0, 0),
        interval_minutes: Some(15.0),
        surface: None,
        linke_turbidity: Some(3.0),
    };

    // 1. Authoritative CPU-only baseline.
    let cpu_only = block_on_ready(analyze_spatial_grid::<EmulatorGpuExecutor>(
        &req, None, &ZeroClock,
    ))
    .expect("CPU grid");
    assert_eq!(cpu_only.backend, ComputeBackend::Cpu);
    assert_eq!(cpu_only.grid.cells.len(), 100);
    assert!(cpu_only.grid.max_direct_sun_hours > cpu_only.grid.min_direct_sun_hours + 3.0);

    // 2. WGSL `f32` GPU execution passes strict CPU parity check (`backend == WebGpu`).
    let gpu_verified = block_on_ready(analyze_spatial_grid(
        &req,
        Some(&EmulatorGpuExecutor),
        &ZeroClock,
    ))
    .expect("GPU parity grid");
    assert_eq!(gpu_verified.backend, ComputeBackend::WebGpu);
    assert!(gpu_verified.gpu_fallback_reason.is_none());
    let report = gpu_verified.gpu_parity.expect("parity report");
    assert!(report.passed, "expected WGSL parity PASS, got {report:?}");
    assert!(report.mean_sun_hours_diff < 0.05);
    assert!(report.mean_irradiation_rel_diff < 0.01);

    // 3. WebGPU runtime failure falls back cleanly to exact CPU reference.
    let failed_fallback = block_on_ready(analyze_spatial_grid(
        &req,
        Some(&FailingGpuExecutor),
        &ZeroClock,
    ))
    .expect("failing GPU fallback");
    assert_eq!(failed_fallback.backend, ComputeBackend::Cpu);
    assert!(
        failed_fallback
            .gpu_fallback_reason
            .as_deref()
            .unwrap()
            .contains("device lost")
    );
    assert_eq!(failed_fallback.grid, cpu_only.grid);

    // 4. Corrupted GPU output exceeding parity tolerance is caught and falls back cleanly to exact CPU reference.
    let parity_fallback = block_on_ready(analyze_spatial_grid(
        &req,
        Some(&CorruptedGpuExecutor),
        &ZeroClock,
    ))
    .expect("corrupted GPU parity fallback");
    assert_eq!(parity_fallback.backend, ComputeBackend::Cpu);
    assert!(!parity_fallback.gpu_parity.unwrap().passed);
    assert!(
        parity_fallback
            .gpu_fallback_reason
            .as_deref()
            .unwrap()
            .contains("exceeded CPU parity tolerance")
    );
    assert_eq!(parity_fallback.grid, cpu_only.grid);
}
