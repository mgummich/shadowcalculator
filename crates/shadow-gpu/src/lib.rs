//! Pure-Rust WGSL compute shader, `f32` GPU storage-buffer packer, deterministic `f32`
//! WGSL reference emulator, and CPU-vs-GPU parity validator for 2D spatial solar grids.

pub mod emulate;
pub mod pack;
pub mod parity;
pub mod wgsl;

pub use emulate::{GpuGridRawOutput, emulate_wgsl_f32};
pub use pack::{
    GpuGridBuffers, GpuPackRequest, HEADER_FLAG_TERRAIN_REFRACTION, LEAF_OFF_TRANSMISSION,
    MAX_RESAMPLED_DEM_DIM, SUNNY_TRANSMISSION_THRESHOLD_F32, pack_spatial_grid_buffers,
};
pub use parity::{ComputeBackend, GpuParityReport, GpuParityTolerance, validate_gpu_parity};
pub use wgsl::{
    BINDING_COUNT, GpuBindingDescriptor, GpuBindingKind, MAX_BINDING_INDEX, SPATIAL_GRID_BINDINGS,
    SPATIAL_GRID_WGSL, WORKGROUP_SIZE, workgroup_count_1d,
};

#[cfg(test)]
mod tests {
    use super::*;
    use opensun_data_model::{
        BuildingObstacle, DataQualityLevel, DataSourceRef, Footprint, Geometry, HeightQuality,
        PhenologyWindow, Position, RoofResult, RoofShape, Scene, SceneOrigin, Source, Transmission,
        VegetationObstacle, data_quality,
    };
    use opensun_geometry::{
        LonLatDeg, PolygonWithHoles, Prism, RayHit, Vec2, Vec3, enu_to_lon_lat, lon_lat_to_enu,
        ray_vs_prism,
    };
    use opensun_solar::{
        DEFAULT_LINKE_TURBIDITY, PlaneOfArrayIrradianceInput, SunPositionInput, SurfaceOrientation,
        civil_from_days, days_from_civil, get_sun_position, plane_of_array_direct_irradiance,
    };
    use opensun_terrain::{
        DemTile, ElevationGrid, Tile, lon_lat_to_tile, tile_key, tile_pixel_to_lon_lat,
    };
    use std::collections::BTreeMap;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    const DEG: f64 = PI / 180.0;

    fn utc_ms(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8) -> f64 {
        (days_from_civil(year, month, day) as f64) * 86_400_000.0
            + f64::from(hour) * 3_600_000.0
            + f64::from(min) * 60_000.0
            + f64::from(sec) * 1_000.0
    }

    fn test_source(id: &str) -> Source {
        Source {
            provider: "test".to_string(),
            source_id: id.to_string(),
        }
    }

    fn rect_ring_lon_lat(origin: LonLatDeg, e0: f64, n0: f64, e1: f64, n1: f64) -> Vec<Position> {
        let corners = [
            Vec2 { e: e0, n: n0 },
            Vec2 { e: e1, n: n0 },
            Vec2 { e: e1, n: n1 },
            Vec2 { e: e0, n: n1 },
            Vec2 { e: e0, n: n0 },
        ];
        corners
            .into_iter()
            .map(|v| {
                let ll = enu_to_lon_lat(origin, v);
                vec![ll.lon, ll.lat]
            })
            .collect()
    }

    fn make_box_building(
        origin: LonLatDeg,
        id: &str,
        bounds_enu: [f64; 4],
        base_height: f64,
        roof_height: f64,
    ) -> BuildingObstacle {
        let [e0, n0, e1, n1] = bounds_enu;
        BuildingObstacle {
            id: id.to_string(),
            footprint: Footprint::Polygon(vec![rect_ring_lon_lat(origin, e0, n0, e1, n1)]),
            base_height,
            roof_height,
            height_quality: HeightQuality::Surveyed,
            source: test_source(id),
            quality: None,
            height_method: None,
            roof: None,
            conflicts: None,
            merged_from: None,
        }
    }

    /// Solve for `(lon, lat)` where topocentric sun at `timestamp_ms` matches `(target_alt, target_az)`
    /// to `< 1e-7` radians via damped finite-difference Newton iterations on `get_sun_position`.
    fn solve_observer_for_sun_angles(
        timestamp_ms: f64,
        target_alt_rad: f64,
        target_az_rad: f64,
        initial_lon: f64,
        initial_lat: f64,
    ) -> LonLatDeg {
        let mut lon = initial_lon;
        let mut lat = initial_lat;
        let wrap_angle = |mut d: f64| -> f64 {
            while d > PI {
                d -= 2.0 * PI;
            }
            while d < -PI {
                d += 2.0 * PI;
            }
            d
        };

        for _ in 0..16 {
            let p0 = get_sun_position(SunPositionInput {
                latitude: lat,
                longitude: lon,
                timestamp: timestamp_ms,
            });
            let f_alt = p0.altitude - target_alt_rad;
            let f_az = wrap_angle(p0.azimuth - target_az_rad);
            if f_alt.abs() < 1e-9 && f_az.abs() < 1e-9 {
                break;
            }

            let h = 1e-4;
            let p_lon = get_sun_position(SunPositionInput {
                latitude: lat,
                longitude: lon + h,
                timestamp: timestamp_ms,
            });
            let p_lat = get_sun_position(SunPositionInput {
                latitude: (lat + h).clamp(-89.9, 89.9),
                longitude: lon,
                timestamp: timestamp_ms,
            });

            let j11 = (p_lon.altitude - p0.altitude) / h;
            let j12 = (p_lat.altitude - p0.altitude) / h;
            let j21 = wrap_angle(p_lon.azimuth - p0.azimuth) / h;
            let j22 = wrap_angle(p_lat.azimuth - p0.azimuth) / h;

            let det = j11 * j22 - j12 * j21;
            assert!(det.abs() > 1e-12, "singular solar Jacobian");
            let d_lon = (j22 * f_alt - j12 * f_az) / det;
            let d_lat = (-j21 * f_alt + j11 * f_az) / det;
            lon -= d_lon.clamp(-10.0, 10.0);
            lat = (lat - d_lat.clamp(-10.0, 10.0)).clamp(-89.5, 89.5);
        }

        let check = get_sun_position(SunPositionInput {
            latitude: lat,
            longitude: lon,
            timestamp: timestamp_ms,
        });
        assert!(
            (check.altitude - target_alt_rad).abs() < 1e-6,
            "altitude residual too large: {} vs {}",
            check.altitude,
            target_alt_rad
        );
        assert!(
            wrap_angle(check.azimuth - target_az_rad).abs() < 1e-6,
            "azimuth residual too large: {} vs {}",
            check.azimuth,
            target_az_rad
        );
        LonLatDeg { lon, lat }
    }

    fn grid_bbox_from_enu(
        origin: LonLatDeg,
        e_min: f64,
        n_min: f64,
        e_max: f64,
        n_max: f64,
    ) -> (f64, f64, f64, f64) {
        let sw = enu_to_lon_lat(origin, Vec2 { e: e_min, n: n_min });
        let ne = enu_to_lon_lat(origin, Vec2 { e: e_max, n: n_max });
        (sw.lat, sw.lon, ne.lat, ne.lon)
    }

    #[test]
    fn wgsl_structural_and_binding_sanity() {
        let src = SPATIAL_GRID_WGSL;
        assert!(src.contains("@compute @workgroup_size(64)"));
        assert!(src.contains("fn main(@builtin(global_invocation_id) gid: vec3<u32>)"));
        assert_eq!(WORKGROUP_SIZE, 64);
        assert_eq!(workgroup_count_1d(0), 0);
        assert_eq!(workgroup_count_1d(1), 1);
        assert_eq!(workgroup_count_1d(64), 1);
        assert_eq!(workgroup_count_1d(65), 2);

        // Verify every binding @binding(0)..=@binding(MAX_BINDING_INDEX) is declared in @group(0).
        for idx in 0..=MAX_BINDING_INDEX {
            let needle = format!("@group(0) @binding({idx})");
            let occurrences = src.matches(&needle).count();
            assert_eq!(
                occurrences, 1,
                "expected exactly 1 declaration of `{needle}`, found {occurrences}"
            );
            assert_eq!(SPATIAL_GRID_BINDINGS[idx as usize].binding, idx);
        }
        assert!(!src.contains(&format!("@binding({})", MAX_BINDING_INDEX + 1)));

        // Verify W3C WebGPU default per-stage limits: <= 8 storage buffers, <= 12 uniform buffers.
        let uniform_count = src.matches("var<uniform>").count();
        let storage_count = src.matches("var<storage,").count();
        assert_eq!(uniform_count, 2);
        assert_eq!(storage_count, 8);
        assert!(storage_count <= 8);
        assert!(uniform_count <= 12);

        // Verify no removed/non-standard WGSL constructs.
        for forbidden in ["isNan(", "isInf(", "++", "--"] {
            assert!(
                !src.contains(forbidden),
                "WGSL must not contain `{forbidden}`"
            );
        }

        // Verify balanced delimiters `{}`, `()`, `[]`.
        let mut braces = 0_i32;
        let mut parens = 0_i32;
        let mut brackets = 0_i32;
        for ch in src.chars() {
            match ch {
                '{' => braces += 1,
                '}' => {
                    braces -= 1;
                    assert!(braces >= 0, "unbalanced closing `}}` in WGSL");
                }
                '(' => parens += 1,
                ')' => {
                    parens -= 1;
                    assert!(parens >= 0, "unbalanced closing `)` in WGSL");
                }
                '[' => brackets += 1,
                ']' => {
                    brackets -= 1;
                    assert!(brackets >= 0, "unbalanced closing `]` in WGSL");
                }
                _ => {}
            }
        }
        assert_eq!(braces, 0, "unclosed `{{` in WGSL");
        assert_eq!(parens, 0, "unclosed `(` in WGSL");
        assert_eq!(brackets, 0, "unclosed `[` in WGSL");
    }

    #[test]
    fn analytic_10m_cube_at_45_deg_south_sun_matches_exact_shadow_footprint() {
        let t_ms = utc_ms(2024, 3, 20, 12, 0, 0);
        let origin = solve_observer_for_sun_angles(t_ms, FRAC_PI_4, PI, 1.8, 45.0);

        let cube = make_box_building(origin, "cube-10m", [-5.0, -5.0, 5.0, 5.0], 0.0, 10.0);
        let scene = Scene {
            origin: SceneOrigin {
                lon: origin.lon,
                lat: origin.lat,
            },
            buildings: vec![cube],
            vegetation: vec![],
            terrain: None,
        };

        // 1 m x 1 m cells covering e in [-15, 15] (30 cols) and n in [-15, 25] (40 rows).
        // Cell centers lie at (-14.5, -13.5, ..., +14.5) x (-14.5, ..., +24.5), avoiding walls at ±5/15.
        let (south, west, north, east) = grid_bbox_from_enu(origin, -15.0, -15.0, 15.0, 25.0);
        let cols = 30;
        let rows = 40;

        let buffers = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &scene,
            terrain: None,
            terrain_step_metres: None,
            terrain_max_distance_metres: None,
            south,
            west,
            north,
            east,
            cols,
            rows,
            height_above_ground: 0.0,
            start_ms: t_ms,
            end_ms: t_ms,
            interval_minutes: 60.0,
            surface: None,
            linke_turbidity: None,
        })
        .expect("pack succeeded");

        assert_eq!(buffers.cell_count, 1_200);
        assert_eq!(buffers.ray_count, 1);
        assert_eq!(buffers.prism_count(), 1);
        assert_eq!(buffers.roof_tri_count(), 0);
        assert_eq!(buffers.dem_cols(), 0);
        assert_eq!(buffers.dem_rows(), 0);

        let out = emulate_wgsl_f32(&buffers);
        assert_eq!(out.direct_sun_hours.len(), 1_200);
        assert_eq!(out.direct_irradiation_wh_per_m2.len(), 1_200);

        let clear_poa_wm2 = buffers.rays_f32[3];
        assert!(clear_poa_wm2 > 400.0);

        for row in 0..rows {
            for col in 0..cols {
                let idx = row * cols + col;
                let cell_e = f64::from(buffers.cells_f32[idx * 4]);
                let cell_n = f64::from(buffers.cells_f32[idx * 4 + 1]);
                let expected_shaded =
                    (-5.0..=5.0).contains(&cell_e) && (-5.0..=15.0).contains(&cell_n);

                if expected_shaded {
                    assert_eq!(
                        out.direct_sun_hours[idx], 0.0,
                        "expected shaded at (e={cell_e:.2}, n={cell_n:.2})"
                    );
                    assert_eq!(out.direct_irradiation_wh_per_m2[idx], 0.0);
                } else {
                    assert!(
                        (out.direct_sun_hours[idx] - 1.0).abs() < 1e-6,
                        "expected lit at (e={cell_e:.2}, n={cell_n:.2}), got {}",
                        out.direct_sun_hours[idx]
                    );
                    assert!(
                        (out.direct_irradiation_wh_per_m2[idx] - clear_poa_wm2).abs() < 1e-3,
                        "expected full clear POA at (e={cell_e:.2}, n={cell_n:.2})"
                    );
                }
            }
        }
    }

    #[test]
    fn lod2_gabled_roof_3d_ridge_and_gable_curtain_extend_beyond_eaves() {
        let t_ms = utc_ms(2024, 3, 20, 12, 0, 0);

        // Build a 10 m x 10 m house [-5..5] x [-5..5], eaves at 3 m, E-W ridge along n = 0 at 9 m.
        let build_gabled_scene = |origin: LonLatDeg| -> Scene {
            let v = |e: f64, n: f64, z: f64| -> Position {
                let ll = enu_to_lon_lat(origin, Vec2 { e, n });
                vec![ll.lon, ll.lat, z]
            };
            let south_slope = vec![
                v(-5.0, -5.0, 3.0),
                v(5.0, -5.0, 3.0),
                v(5.0, 0.0, 9.0),
                v(-5.0, 0.0, 9.0),
                v(-5.0, -5.0, 3.0),
            ];
            let north_slope = vec![
                v(5.0, 5.0, 3.0),
                v(-5.0, 5.0, 3.0),
                v(-5.0, 0.0, 9.0),
                v(5.0, 0.0, 9.0),
                v(5.0, 5.0, 3.0),
            ];
            let mut house =
                make_box_building(origin, "gabled-house", [-5.0, -5.0, 5.0, 5.0], 0.0, 3.0);
            house.roof = Some(RoofResult {
                shape: RoofShape::Gabled,
                ridge_height: Some(9.0),
                quality: data_quality(
                    DataQualityLevel::Authoritative,
                    DataSourceRef::new("cityjson", Some("gabled-house".to_string())),
                    vec![],
                    vec![],
                ),
                faces_3d: vec![vec![south_slope], vec![north_slope]],
            });
            Scene {
                origin: SceneOrigin {
                    lon: origin.lon,
                    lat: origin.lat,
                },
                buildings: vec![house],
                vegetation: vec![],
                terrain: None,
            }
        };

        // 1. 45 deg due-South sun: flat eaves (3 m at n = +5) only reaches n = 8.0 m,
        //    whereas 9 m ridge along n = 0 casts shadow out to n = 9.0 m!
        let origin_south = solve_observer_for_sun_angles(t_ms, FRAC_PI_4, PI, 1.8, 45.0);
        let scene_south = build_gabled_scene(origin_south);
        let (south, west, north, east) = grid_bbox_from_enu(origin_south, -6.0, 7.0, 6.0, 11.0);
        // 12 cols x 8 rows -> 1.0 m E step, 0.5 m N step (row centers at n = 7.25, 7.75, 8.25, 8.75, 9.25, ...)
        let buffers_s = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &scene_south,
            terrain: None,
            terrain_step_metres: None,
            terrain_max_distance_metres: None,
            south,
            west,
            north,
            east,
            cols: 12,
            rows: 8,
            height_above_ground: 0.0,
            start_ms: t_ms,
            end_ms: t_ms,
            interval_minutes: 60.0,
            surface: None,
            linke_turbidity: None,
        })
        .expect("pack south gabled succeeded");

        assert!(buffers_s.roof_tri_count() >= 8);
        let out_s = emulate_wgsl_f32(&buffers_s);

        // Row 2 (n ≈ 8.25 m) and Row 3 (n ≈ 8.75 m) at col 6 (e ≈ +0.5 m): beyond flat-eaves 8.0 m -> SHADED by 9 m ridge!
        assert_eq!(out_s.direct_sun_hours[2 * 12 + 6], 0.0);
        assert_eq!(out_s.direct_sun_hours[3 * 12 + 6], 0.0);
        // Row 4 (n ≈ 9.25 m) at col 6 (e ≈ +0.5 m): beyond 9.0 m ridge shadow -> LIT!
        assert!((out_s.direct_sun_hours[4 * 12 + 6] - 1.0).abs() < 1e-6);

        // 2. 45 deg due-West sun (az = 3π/2): East vertical gable curtain at e = +5 casts a
        //    triangular shadow apex to e = 5 + 9 = 14.0 m along n = 0, while flank (e = 11.5, n = 3.5) is LIT!
        let origin_west =
            solve_observer_for_sun_angles(t_ms, FRAC_PI_4, 3.0 * FRAC_PI_2, 47.0, 0.0);
        let scene_west = build_gabled_scene(origin_west);
        let (s2, w2, n2, e2) = grid_bbox_from_enu(origin_west, 8.0, -5.0, 16.0, 5.0);
        // 8 cols (e centers 8.5, 9.5, 10.5, 11.5, 12.5, 13.5, 14.5, 15.5) x 10 rows (n centers -4.5..+4.5)
        let buffers_w = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &scene_west,
            terrain: None,
            terrain_step_metres: None,
            terrain_max_distance_metres: None,
            south: s2,
            west: w2,
            north: n2,
            east: e2,
            cols: 8,
            rows: 10,
            height_above_ground: 0.0,
            start_ms: t_ms,
            end_ms: t_ms,
            interval_minutes: 60.0,
            surface: None,
            linke_turbidity: None,
        })
        .expect("pack west gabled succeeded");
        let out_w = emulate_wgsl_f32(&buffers_w);

        // Apex centerline (row 5 -> n ≈ +0.5 m, gable height = 8.4 m -> shadow reaches e = 13.4 m):
        // col 4 (e ≈ 12.5 m) is SHADED by the vertical gable curtain; col 6 (e ≈ 14.5 m) is LIT!
        assert_eq!(out_w.direct_sun_hours[5 * 8 + 4], 0.0);
        assert!((out_w.direct_sun_hours[5 * 8 + 6] - 1.0).abs() < 1e-6);
        // Off-apex flank (row 8 -> n ≈ +3.5 m, gable height = 4.8 m -> shadow reaches e = 9.8 m):
        // col 3 (e ≈ 11.5 m) is LIT!
        assert!((out_w.direct_sun_hours[8 * 8 + 3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn canopy_transmission_phenology_courtyard_hole_and_multipolygon_deduplication() {
        // 1. MultiPolygon deduplication vs distinct vegetation obstacles + courtyard hole.
        let t_summer = utc_ms(2024, 3, 20, 12, 0, 0);
        let origin = solve_observer_for_sun_angles(t_summer, FRAC_PI_4, PI, 1.8, 45.0);

        // MultiPolygon tree at e in [-12, -4] with TWO south-to-north canopy lobes along the ray from (-8, +6, 0):
        // ray from (-8, +6, 0) toward due-South 45° passes through (-8, +4, 2) [lobe 1: n in 2..5, u in 0..8]
        // AND (-8, -1, 7) [lobe 2: n in -3..0, u in 0..8]. Same obstacle -> must apply 0.4 ONCE, not 0.16!
        let multi_tree = VegetationObstacle {
            id: "multi-tree".to_string(),
            geometry: Geometry::MultiPolygon(vec![
                vec![rect_ring_lon_lat(origin, -12.0, 2.0, -4.0, 5.0)],
                vec![rect_ring_lon_lat(origin, -12.0, -3.0, -4.0, 0.0)],
            ]),
            base_height: 0.0,
            top_height: 8.0,
            transmission: Transmission { direct: 0.4 },
            phenology: Some(PhenologyWindow {
                leaf_on_start: 60,
                leaf_on_end: 300,
            }),
            source: test_source("multi-tree"),
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        };

        // Two SEPARATE trees at e in [4, 12] occupying the same two north bands -> must multiply 0.4 * 0.4 = 0.16!
        let tree_a = VegetationObstacle {
            id: "separate-a".to_string(),
            geometry: Geometry::Polygon(vec![rect_ring_lon_lat(origin, 4.0, 2.0, 12.0, 5.0)]),
            base_height: 0.0,
            top_height: 8.0,
            transmission: Transmission { direct: 0.4 },
            phenology: None,
            source: test_source("separate-a"),
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        };
        let tree_b = VegetationObstacle {
            id: "separate-b".to_string(),
            geometry: Geometry::Polygon(vec![rect_ring_lon_lat(origin, 4.0, -3.0, 12.0, 0.0)]),
            base_height: 0.0,
            top_height: 8.0,
            transmission: Transmission { direct: 0.4 },
            phenology: None,
            source: test_source("separate-b"),
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        };

        // Courtyard building centered around e = 25, n = 6: outer [17..33] x [-2..14], hole [20..30] x [1..11], height 3 m.
        // Observer at (25, 6, 0) inside courtyard casts ray to u = 3 m at (25, 3), still inside hole -> LIT!
        let courtyard_building = BuildingObstacle {
            id: "courtyard".to_string(),
            footprint: Footprint::Polygon(vec![
                rect_ring_lon_lat(origin, 17.0, -2.0, 33.0, 14.0),
                rect_ring_lon_lat(origin, 20.0, 1.0, 30.0, 11.0),
            ]),
            base_height: 0.0,
            roof_height: 3.0,
            height_quality: HeightQuality::Surveyed,
            source: test_source("courtyard"),
            quality: None,
            height_method: None,
            roof: None,
            conflicts: None,
            merged_from: None,
        };

        let scene = Scene {
            origin: SceneOrigin {
                lon: origin.lon,
                lat: origin.lat,
            },
            buildings: vec![courtyard_building],
            vegetation: vec![tree_b, multi_tree, tree_a],
            terrain: None,
        };

        // 1-row grid of 45 cols (1 m wide) from e = -15..30, n = 5.5..6.5 (row center n = 6.0 m):
        // - col 7 -> e = -7.5 m (behind multi-tree: attenuation = 0.4 -> sun_hours = 0.0, wh = 0.4 * clear)
        // - col 15 -> e = +0.5 m (unobstructed gap: attenuation = 1.0 -> sun_hours = 1.0, wh = 1.0 * clear)
        // - col 23 -> e = +8.5 m (behind separate-a + separate-b: attenuation = 0.16 -> wh = 0.16 * clear)
        // - col 40 -> e = +25.5 m (inside courtyard hole: unobstructed -> sun_hours = 1.0, wh = 1.0 * clear)
        let (south, west, north, east) = grid_bbox_from_enu(origin, -15.0, 5.5, 30.0, 6.5);
        let buffers = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &scene,
            terrain: None,
            terrain_step_metres: None,
            terrain_max_distance_metres: None,
            south,
            west,
            north,
            east,
            cols: 45,
            rows: 1,
            height_above_ground: 0.0,
            start_ms: t_summer,
            end_ms: t_summer,
            interval_minutes: 60.0,
            surface: None,
            linke_turbidity: None,
        })
        .expect("pack vegetation succeeded");

        let out = emulate_wgsl_f32(&buffers);
        let clear_wh = out.direct_irradiation_wh_per_m2[15];
        assert!((out.direct_sun_hours[15] - 1.0).abs() < 1e-6);
        assert!(clear_wh > 400.0);

        // MultiPolygon deduplicated: 0.4x clear_wh (< 0.5 sunny threshold -> 0.0 sun hours).
        assert_eq!(out.direct_sun_hours[7], 0.0);
        assert!(
            (out.direct_irradiation_wh_per_m2[7] - 0.4 * clear_wh).abs() < 1e-2,
            "expected 0.4 * {clear_wh}, got {}",
            out.direct_irradiation_wh_per_m2[7]
        );

        // Two separate trees multiplied: 0.16x clear_wh.
        assert_eq!(out.direct_sun_hours[23], 0.0);
        assert!(
            (out.direct_irradiation_wh_per_m2[23] - 0.16 * clear_wh).abs() < 1e-2,
            "expected 0.16 * {clear_wh}, got {}",
            out.direct_irradiation_wh_per_m2[23]
        );

        // Courtyard hole cell is lit!
        assert!((out.direct_sun_hours[40] - 1.0).abs() < 1e-6);
        assert!((out.direct_irradiation_wh_per_m2[40] - clear_wh).abs() < 1e-2);

        // 2. Leaf-off winter phenology: outside [100, 280), day 80 (2024-03-20) resolves to 0.55 >= 0.5 -> SUNNY!
        let mut winter_scene = scene.clone();
        winter_scene.vegetation[1].phenology = Some(PhenologyWindow {
            leaf_on_start: 120,
            leaf_on_end: 280,
        });
        let winter_buffers = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &winter_scene,
            terrain: None,
            terrain_step_metres: None,
            terrain_max_distance_metres: None,
            south,
            west,
            north,
            east,
            cols: 45,
            rows: 1,
            height_above_ground: 0.0,
            start_ms: t_summer,
            end_ms: t_summer,
            interval_minutes: 60.0,
            surface: None,
            linke_turbidity: None,
        })
        .expect("pack leaf-off succeeded");
        let winter_out = emulate_wgsl_f32(&winter_buffers);
        let (_, m, _) = civil_from_days((t_summer / 86_400_000.0).floor() as i64);
        assert_eq!(m, 3);
        assert!((winter_out.direct_sun_hours[7] - 1.0).abs() < 1e-6);
        assert!((winter_out.direct_irradiation_wh_per_m2[7] - 0.55 * clear_wh).abs() < 1e-2);
    }

    #[test]
    fn dem_ridge_horizon_blocks_low_sun_clears_high_sun_and_handles_missing_tile_nan() {
        const Z: u32 = 14;
        const SIZE: u32 = 16;

        // Winter solstice solar noon at 52°N: sun is due South at ~14.56° altitude.
        // At 60.5°N on the same instant: sun is due South at ~6.06° altitude.
        // Place a 160 m high E-W ridge 1000 m South (n in [-1150..-850] -> horizon atan2(160, 850..1150) ≈ 9.5°..10.7°):
        // -> At 60.5°N (alt ~6.06° < 9.5°): BLOCKED by DEM ridge!
        // -> At 52.0°N (alt ~14.56° > 10.7°): CLEARS DEM ridge!
        let t_ms = utc_ms(2024, 12, 21, 12, 0, 0);

        let build_ridge_dem = |origin: LonLatDeg, drop_far_south_tile: bool| -> ElevationGrid {
            let home = lon_lat_to_tile(origin.lon, origin.lat, Z);
            let mut tiles = BTreeMap::new();
            for tx in (home.x - 2)..=(home.x + 2) {
                for ty in (home.y - 2)..=(home.y + 3) {
                    if drop_far_south_tile && ty == home.y + 3 {
                        continue;
                    }
                    let mut heights = vec![0.0_f32; (SIZE * SIZE) as usize];
                    for py in 0..SIZE {
                        for px in 0..SIZE {
                            let ll =
                                tile_pixel_to_lon_lat(Tile { z: Z, x: tx, y: ty }, px, py, SIZE);
                            let enu = lon_lat_to_enu(origin, ll);
                            heights[(py * SIZE + px) as usize] =
                                if (-1_150.0..=-850.0).contains(&enu.n) {
                                    160.0
                                } else {
                                    0.0
                                };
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
        };

        // Case A: Low due-South sun (6.0° < ~10° ridge horizon) -> blocked!
        let origin_low = solve_observer_for_sun_angles(t_ms, 6.0 * DEG, PI, 0.0, 60.5);
        let dem_low = build_ridge_dem(origin_low, true);
        let scene_low = Scene {
            origin: SceneOrigin {
                lon: origin_low.lon,
                lat: origin_low.lat,
            },
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let (s_low, w_low, n_low, e_low) = grid_bbox_from_enu(origin_low, -40.0, -40.0, 40.0, 40.0);
        let buf_low = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &scene_low,
            terrain: Some(&dem_low),
            terrain_step_metres: Some(25.0),
            terrain_max_distance_metres: Some(2_000.0),
            south: s_low,
            west: w_low,
            north: n_low,
            east: e_low,
            cols: 4,
            rows: 4,
            height_above_ground: 1.6,
            start_ms: t_ms,
            end_ms: t_ms,
            interval_minutes: 60.0,
            surface: None,
            linke_turbidity: None,
        })
        .expect("pack low-sun DEM succeeded");
        assert!(buf_low.dem_cols() >= 2 && buf_low.dem_rows() >= 2);
        let out_low = emulate_wgsl_f32(&buf_low);
        for (&sh, &wh) in out_low
            .direct_sun_hours
            .iter()
            .zip(&out_low.direct_irradiation_wh_per_m2)
        {
            assert_eq!(sh, 0.0, "6 deg sun must be blocked by ~10 deg ridge");
            assert_eq!(wh, 0.0);
        }

        // Case B: Higher due-South sun (15.0° > ~10.7° ridge horizon) + missing south border tile (`NaN` texels)
        // -> march crosses the 1000 m ridge without blocking and terminates cleanly at the NaN hole edge!
        let origin_high = solve_observer_for_sun_angles(t_ms, 15.0 * DEG, PI, 0.0, 51.5);
        let dem_high = build_ridge_dem(origin_high, true);
        let scene_high = Scene {
            origin: SceneOrigin {
                lon: origin_high.lon,
                lat: origin_high.lat,
            },
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let (s_hi, w_hi, n_hi, e_hi) = grid_bbox_from_enu(origin_high, -40.0, -40.0, 40.0, 40.0);
        let buf_high = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &scene_high,
            terrain: Some(&dem_high),
            terrain_step_metres: Some(25.0),
            terrain_max_distance_metres: Some(5_000.0),
            south: s_hi,
            west: w_hi,
            north: n_hi,
            east: e_hi,
            cols: 4,
            rows: 4,
            height_above_ground: 1.6,
            start_ms: t_ms,
            end_ms: t_ms,
            interval_minutes: 60.0,
            surface: None,
            linke_turbidity: None,
        })
        .expect("pack high-sun DEM succeeded");
        assert!(
            buf_high.dem_heights_f32.iter().any(|h| h.is_nan()),
            "missing border tile must mark uncovered texels with f32::NAN"
        );
        let out_high = emulate_wgsl_f32(&buf_high);
        for (&sh, &wh) in out_high
            .direct_sun_hours
            .iter()
            .zip(&out_high.direct_irradiation_wh_per_m2)
        {
            assert!(
                (sh - 1.0).abs() < 1e-6,
                "15 deg sun must clear ~10 deg ridge"
            );
            assert!(wh.is_finite() && wh > 150.0);
        }
    }

    #[test]
    fn parity_validator_passes_vs_f64_reference_and_rejects_perturbed_nan_or_truncated_gpu_output()
    {
        let origin = LonLatDeg {
            lon: 7.8421,
            lat: 47.999,
        };
        let building = make_box_building(origin, "tower", [-6.0, -6.0, 6.0, 6.0], 0.0, 12.0);
        let tree = VegetationObstacle {
            id: "oak".to_string(),
            geometry: Geometry::Polygon(vec![rect_ring_lon_lat(origin, 10.0, -4.0, 18.0, 4.0)]),
            base_height: 2.0,
            top_height: 9.0,
            transmission: Transmission { direct: 0.35 },
            phenology: None,
            source: test_source("oak"),
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        };
        let scene = Scene {
            origin: SceneOrigin {
                lon: origin.lon,
                lat: origin.lat,
            },
            buildings: vec![building],
            vegetation: vec![tree],
            terrain: None,
        };

        let start_ms = utc_ms(2024, 6, 21, 5, 0, 0);
        let end_ms = utc_ms(2024, 6, 21, 19, 0, 0);
        let interval_minutes = 15.0;
        let dt_hours = interval_minutes / 60.0;
        let height_above_ground = 1.5;

        let (south, west, north, east) = grid_bbox_from_enu(origin, -24.0, -16.0, 28.0, 24.0);
        let cols = 14;
        let rows = 11;

        let buffers = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &scene,
            terrain: None,
            terrain_step_metres: None,
            terrain_max_distance_metres: None,
            south,
            west,
            north,
            east,
            cols,
            rows,
            height_above_ground,
            start_ms,
            end_ms,
            interval_minutes,
            surface: None,
            linke_turbidity: None,
        })
        .expect("pack parity grid succeeded");

        let gpu = emulate_wgsl_f32(&buffers);

        // Interleaved vec2<f32> WebGPU staging buffer roundtrip check.
        let interleaved = gpu.to_interleaved_vec2();
        let decoded =
            GpuGridRawOutput::from_interleaved_vec2(&interleaved, cols * rows).expect("decode ok");
        assert_eq!(decoded, gpu);

        // Build authoritative f64 reference per cell using exact per-cell topocentric sun position
        // and f64 `opensun_geometry::ray_vs_prism`.
        let b_prism = Prism {
            footprint: PolygonWithHoles {
                outer: vec![
                    Vec2 { e: -6.0, n: -6.0 },
                    Vec2 { e: 6.0, n: -6.0 },
                    Vec2 { e: 6.0, n: 6.0 },
                    Vec2 { e: -6.0, n: 6.0 },
                ],
                holes: vec![],
            },
            base_height: 0.0,
            roof_height: 12.0,
        };
        let v_prism = Prism {
            footprint: PolygonWithHoles {
                outer: vec![
                    Vec2 { e: 10.0, n: -4.0 },
                    Vec2 { e: 18.0, n: -4.0 },
                    Vec2 { e: 18.0, n: 4.0 },
                    Vec2 { e: 10.0, n: 4.0 },
                ],
                holes: vec![],
            },
            base_height: 2.0,
            roof_height: 9.0,
        };

        let step_ms = interval_minutes * 60_000.0;
        let mut cpu_sun_hours = Vec::with_capacity(cols * rows);
        let mut cpu_direct_wh = Vec::with_capacity(cols * rows);

        for row in 0..rows {
            let lat = south + ((row as f64 + 0.5) / (rows as f64)) * (north - south);
            for col in 0..cols {
                let lon = west + ((col as f64 + 0.5) / (cols as f64)) * (east - west);
                let enu = lon_lat_to_enu(origin, LonLatDeg { lon, lat });
                let obs = Vec3 {
                    e: enu.e,
                    n: enu.n,
                    u: height_above_ground,
                };
                let mut sunny = 0_usize;
                let mut sum_poa = 0.0_f64;
                let mut k = 0_usize;
                loop {
                    let t_k = start_ms + ((k as f64) * step_ms).round();
                    if t_k > end_ms {
                        break;
                    }
                    let pos = get_sun_position(SunPositionInput {
                        latitude: lat,
                        longitude: lon,
                        timestamp: t_k,
                    });
                    if pos.altitude > 0.0 {
                        let dir = Vec3 {
                            e: pos.direction_enu.e,
                            n: pos.direction_enu.n,
                            u: pos.direction_enu.u,
                        };
                        let att = if matches!(ray_vs_prism(obs, dir, &b_prism), RayHit::Hit { .. })
                        {
                            0.0
                        } else if matches!(ray_vs_prism(obs, dir, &v_prism), RayHit::Hit { .. }) {
                            0.35
                        } else {
                            1.0
                        };
                        if att >= 0.5 {
                            sunny += 1;
                        }
                        let poa = plane_of_array_direct_irradiance(PlaneOfArrayIrradianceInput {
                            altitude_rad: pos.altitude,
                            azimuth_rad: pos.azimuth,
                            attenuation: att,
                            surface: None,
                            earth_sun_distance_au: pos.earth_sun_distance_au,
                            elevation_metres: 0.0,
                            linke_turbidity: DEFAULT_LINKE_TURBIDITY,
                        })
                        .unwrap();
                        sum_poa += poa.poa_direct_wm2;
                    }
                    k += 1;
                }
                cpu_sun_hours.push((sunny as f64) * dt_hours);
                cpu_direct_wh.push(sum_poa * dt_hours);
            }
        }

        // 1. Unperturbed GPU emulator passes tight parity against f64 per-cell reference.
        let report =
            validate_gpu_parity(&cpu_sun_hours, &cpu_direct_wh, &gpu, cols, dt_hours, None)
                .unwrap();
        assert!(report.passed, "expected parity PASS, got {report:?}");
        assert_eq!(report.cell_count, cols * rows);
        assert!(report.max_sun_hours_diff <= dt_hours + 1e-2);
        assert!(report.mean_sun_hours_diff < 0.05);
        assert!(report.mean_irradiation_rel_diff < 0.005);

        // 2. Perturbed GPU output (interior bias) cleanly reports `passed == false`.
        let mut perturbed = gpu.clone();
        perturbed.direct_sun_hours[0] += 1.5;
        let rep_sh = validate_gpu_parity(
            &cpu_sun_hours,
            &cpu_direct_wh,
            &perturbed,
            cols,
            dt_hours,
            None,
        )
        .unwrap();
        assert!(!rep_sh.passed);

        let mut perturbed_wh = gpu.clone();
        for v in &mut perturbed_wh.direct_irradiation_wh_per_m2 {
            *v *= 1.10;
        }
        let rep_wh = validate_gpu_parity(
            &cpu_sun_hours,
            &cpu_direct_wh,
            &perturbed_wh,
            cols,
            dt_hours,
            None,
        )
        .unwrap();
        assert!(!rep_wh.passed);

        // 3. NaN in GPU output returns structured `Failure::MalformedInput`.
        let mut nan_gpu = gpu.clone();
        nan_gpu.direct_irradiation_wh_per_m2[5] = f32::NAN;
        let nan_err = validate_gpu_parity(
            &cpu_sun_hours,
            &cpu_direct_wh,
            &nan_gpu,
            cols,
            dt_hours,
            None,
        )
        .unwrap_err();
        assert_eq!(nan_err.kind_str(), "malformed-input");

        // 4. Truncated GPU output returns structured `Failure::MalformedInput`.
        let mut truncated_gpu = gpu.clone();
        truncated_gpu.direct_sun_hours.pop();
        let trunc_err = validate_gpu_parity(
            &cpu_sun_hours,
            &cpu_direct_wh,
            &truncated_gpu,
            cols,
            dt_hours,
            None,
        )
        .unwrap_err();
        assert_eq!(trunc_err.kind_str(), "malformed-input");

        assert_eq!(ComputeBackend::Cpu.as_str(), "cpu");
        assert_eq!(ComputeBackend::WebGpu.as_str(), "webgpu");
    }

    #[test]
    fn empty_night_scene_packs_non_empty_dummy_buffers_and_is_deterministic() {
        let origin = LonLatDeg {
            lon: 0.0,
            lat: 48.0,
        };
        let scene = Scene {
            origin: SceneOrigin {
                lon: origin.lon,
                lat: origin.lat,
            },
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let night_ms = utc_ms(2024, 12, 21, 0, 0, 0);
        let req = GpuPackRequest {
            scene: &scene,
            terrain: None,
            terrain_step_metres: None,
            terrain_max_distance_metres: None,
            south: 47.999,
            west: -0.001,
            north: 48.001,
            east: 0.001,
            cols: 3,
            rows: 2,
            height_above_ground: 1.6,
            start_ms: night_ms,
            end_ms: night_ms + 3_600_000.0,
            interval_minutes: 30.0,
            surface: None,
            linke_turbidity: None,
        };

        let b1 = pack_spatial_grid_buffers(&req).expect("night pack ok");
        let b2 = pack_spatial_grid_buffers(&req).expect("night pack deterministic");
        assert_eq!(b1, b2);

        assert_eq!(b1.ray_count, 0);
        assert_eq!(b1.prism_count(), 0);
        assert_eq!(b1.roof_tri_count(), 0);
        assert_eq!(b1.dem_cols(), 0);
        assert_eq!(b1.dem_rows(), 0);

        // Every WebGPU storage buffer meets its WGSL minimum binding byte size even when logical count is 0.
        assert!(b1.cells_binding_f32().len() * 4 >= 16);
        assert!(b1.rays_binding_f32().len() * 4 >= 16);
        assert!(b1.prisms_binding_f32().len() * 4 >= 16);
        assert!(b1.rings_binding_u32().len() * 4 >= 16);
        assert!(b1.verts_binding_f32().len() * 4 >= 8);
        assert!(b1.roof_tris_binding_f32().len() * 4 >= 48);
        assert!(b1.dem_heights_binding_f32().len() * 4 >= 4);

        let out = emulate_wgsl_f32(&b1);
        assert_eq!(out.direct_sun_hours, vec![0.0; 6]);
        assert_eq!(out.direct_irradiation_wh_per_m2, vec![0.0; 6]);

        let rep = validate_gpu_parity(&[0.0; 6], &[0.0; 6], &out, 3, 0.5, None).unwrap();
        assert!(rep.passed);
        assert_eq!(rep.mean_irradiation_rel_diff, 0.0);
    }

    #[test]
    fn oriented_surface_self_shading_and_request_validation() {
        let t_ms = utc_ms(2024, 3, 20, 12, 0, 0);
        let origin = solve_observer_for_sun_angles(t_ms, FRAC_PI_4, PI, 1.8, 45.0);
        let scene = Scene {
            origin: SceneOrigin {
                lon: origin.lon,
                lat: origin.lat,
            },
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let (south, west, north, east) = grid_bbox_from_enu(origin, -5.0, -5.0, 5.0, 5.0);

        let base_req = GpuPackRequest {
            scene: &scene,
            terrain: None,
            terrain_step_metres: None,
            terrain_max_distance_metres: None,
            south,
            west,
            north,
            east,
            cols: 2,
            rows: 2,
            height_above_ground: 2.0,
            start_ms: t_ms,
            end_ms: t_ms,
            interval_minutes: 60.0,
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_2,
                azimuth_rad: 0.0,
            }),
            linke_turbidity: None,
        };

        // North-facing vertical wall under due-South sun is self-shaded -> 0 active rays, 0 Wh/m².
        let north_buf = pack_spatial_grid_buffers(&base_req).expect("north wall pack ok");
        assert_eq!(north_buf.ray_count, 0);
        let north_out = emulate_wgsl_f32(&north_buf);
        assert_eq!(north_out.direct_sun_hours, vec![0.0; 4]);
        assert_eq!(north_out.direct_irradiation_wh_per_m2, vec![0.0; 4]);

        // South-facing vertical wall under due-South 45° sun receives positive direct POA irradiation.
        let south_buf = pack_spatial_grid_buffers(&GpuPackRequest {
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_2,
                azimuth_rad: PI,
            }),
            ..base_req
        })
        .expect("south wall pack ok");
        assert_eq!(south_buf.ray_count, 1);
        let south_out = emulate_wgsl_f32(&south_buf);
        assert_eq!(south_out.direct_sun_hours, vec![1.0; 4]);
        assert!(
            south_out
                .direct_irradiation_wh_per_m2
                .iter()
                .all(|&w| w > 400.0)
        );

        // Malformed request checks.
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                cols: 0,
                ..base_req
            })
            .is_err()
        );
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                south: north + 0.01,
                ..base_req
            })
            .is_err()
        );
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                end_ms: t_ms - 1.0,
                ..base_req
            })
            .is_err()
        );
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                interval_minutes: 0.0,
                ..base_req
            })
            .is_err()
        );
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                linke_turbidity: Some(0.5),
                ..base_req
            })
            .is_err()
        );
        // Zero-area bbox (`south == north`, `west == east`), > 4096 cells, sub-second cadence, and oversized windows rejected.
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                south: north,
                ..base_req
            })
            .is_err()
        );
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                west: east,
                ..base_req
            })
            .is_err()
        );
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                cols: 65,
                rows: 65,
                ..base_req
            })
            .is_err()
        );
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                interval_minutes: 1e-18,
                ..base_req
            })
            .is_err()
        );
        assert!(
            pack_spatial_grid_buffers(&GpuPackRequest {
                end_ms: t_ms + 86_400_000.0 * 400.0,
                interval_minutes: 1.0,
                ..base_req
            })
            .is_err()
        );

        // Degenerate 3-point `[A, B, A]` 3D roof ring produces 0 spurious roof/gable triangles (matching CPU).
        let mut deg_roof_bldg =
            make_box_building(origin, "deg-roof", [-2.0, -2.0, 2.0, 2.0], 0.0, 5.0);
        deg_roof_bldg.roof = Some(RoofResult {
            shape: RoofShape::Gabled,
            ridge_height: Some(8.0),
            quality: data_quality(
                DataQualityLevel::Authoritative,
                DataSourceRef {
                    provider: "cityjson".to_string(),
                    source_id: Some("deg-roof".to_string()),
                    dataset: None,
                    version: None,
                },
                vec![],
                vec![],
            ),
            faces_3d: vec![vec![vec![
                vec![origin.lon, origin.lat, 5.0],
                vec![origin.lon + 0.0001, origin.lat, 8.0],
                vec![origin.lon, origin.lat, 5.0],
            ]]],
        });
        let deg_scene = Scene {
            origin: SceneOrigin {
                lon: origin.lon,
                lat: origin.lat,
            },
            buildings: vec![deg_roof_bldg],
            vegetation: vec![],
            terrain: None,
        };
        let deg_buf = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &deg_scene,
            ..base_req
        })
        .expect("degenerate [A, B, A] roof ring skipped cleanly");
        assert_eq!(deg_buf.roof_tri_count(), 0);

        // Window straddling deciduous phenology transition across UTC midnight returns DataLimitation for CPU fallback.
        let straddle_veg = VegetationObstacle {
            id: "oak-transition".to_string(),
            geometry: Geometry::Polygon(vec![rect_ring_lon_lat(origin, -3.0, -3.0, 3.0, 3.0)]),
            base_height: 1.0,
            top_height: 8.0,
            transmission: Transmission { direct: 0.2 },
            phenology: Some(PhenologyWindow {
                leaf_on_start: 81, // 2024-03-21 (leap year DOY 81)
                leaf_on_end: 300,
            }),
            source: test_source("oak-transition"),
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        };
        let straddle_scene = Scene {
            origin: SceneOrigin {
                lon: origin.lon,
                lat: origin.lat,
            },
            buildings: vec![],
            vegetation: vec![straddle_veg],
            terrain: None,
        };
        let straddle_err = pack_spatial_grid_buffers(&GpuPackRequest {
            scene: &straddle_scene,
            start_ms: utc_ms(2024, 3, 20, 20, 0, 0),
            end_ms: utc_ms(2024, 3, 21, 6, 0, 0),
            interval_minutes: 30.0,
            ..base_req
        })
        .unwrap_err();
        assert_eq!(straddle_err.kind_str(), "data-limitation");
    }
}
