//! Authoritative CPU point sun visibility, oriented-surface self-shading, and clear-sky POA beam irradiance.

use crate::bvh::RayAccel;
use crate::scene::{
    Observer, PreparedScene, TerrainInput, ground_elevation, prepare_scene,
    resolve_obstacle_transmission, validate_lon_lat, validate_observer,
};
use crate::svf::{SkyViewOptions, sky_view_with_prepared};
use opensun_data_model::{Failure, OpenSunResult, Scene};
use opensun_geometry::{LonLatDeg, Vec3, lon_lat_to_enu};
use opensun_solar::{
    DEFAULT_ALBEDO, DEFAULT_LINKE_TURBIDITY, GlobalTiltedIrradianceInput, SELF_SHADE_COS_EPS,
    SunPositionInput, global_tilted_irradiance, surface_cos_incidence, try_get_sun_position,
};
use opensun_terrain::{HorizonMarchOptions, is_sun_blocked_by_terrain, march_terrain_horizon};
use serde::{Deserialize, Serialize};

/// Direct-beam transmission fraction at or above which an observer is classified as `sunny`.
pub const SUNNY_TRANSMISSION_THRESHOLD: f64 = 0.5;

/// Geometric solar angles in radians (`azimuth_rad`: `0 = North`, increasing clockwise).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SunAngles {
    pub altitude_rad: f64,
    pub azimuth_rad: f64,
}

/// Evaluation instant: UTC epoch milliseconds or explicit geometric sun angles.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum When {
    Timestamp(f64),
    Angles(SunAngles),
}

impl When {
    pub fn timestamp_ms(self) -> Option<f64> {
        match self {
            Self::Timestamp(ts) => Some(ts),
            Self::Angles(_) => None,
        }
    }
}

impl From<f64> for When {
    fn from(ts: f64) -> Self {
        Self::Timestamp(ts)
    }
}

impl From<SunAngles> for When {
    fn from(angles: SunAngles) -> Self {
        Self::Angles(angles)
    }
}

/// Cause determining the direct-beam visibility outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Occlusion {
    SunBelowHorizon,
    SurfaceSelfShaded {
        #[serde(rename = "cosIncidence")]
        cos_incidence: f64,
    },
    Clear,
    Terrain {
        #[serde(rename = "horizonAltitudeRad")]
        horizon_altitude_rad: f64,
    },
    Building {
        #[serde(rename = "obstacleId")]
        obstacle_id: String,
    },
    Vegetation {
        #[serde(rename = "obstacleIds")]
        obstacle_ids: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PointVisibility {
    pub sunny: bool,
    pub attenuation: f64,
    pub sun: SunAngles,
    pub occlusion: Occlusion,
    pub cos_incidence: f64,
    pub dni_wm2: f64,
    pub direct_irradiance_wm2: f64,
    pub ghi_wm2: f64,
    pub dhi_wm2: f64,
    pub diffuse_irradiance_wm2: f64,
    pub reflected_irradiance_wm2: f64,
    pub gti_wm2: f64,
    pub limitations: Vec<Failure>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ResolvedSun {
    pub sun: SunAngles,
    pub earth_sun_distance_au: f64,
    pub timestamp_ms: Option<f64>,
}

/// Unit ENU vector pointing toward the sun.
pub fn sun_direction_enu(sun: SunAngles) -> Vec3 {
    let c = sun.altitude_rad.cos();
    Vec3 {
        e: c * sun.azimuth_rad.sin(),
        n: c * sun.azimuth_rad.cos(),
        u: sun.altitude_rad.sin(),
    }
}

pub(crate) fn resolve_sun_at_coords(lon: f64, lat: f64, when: When) -> OpenSunResult<ResolvedSun> {
    validate_lon_lat(lon, lat, "observer")?;
    match when {
        When::Angles(sun) => {
            if !sun.altitude_rad.is_finite() || !sun.azimuth_rad.is_finite() {
                return Err(Failure::malformed(
                    "sun altitude_rad and azimuth_rad must be finite radians",
                ));
            }
            Ok(ResolvedSun {
                sun,
                earth_sun_distance_au: 1.0,
                timestamp_ms: None,
            })
        }
        When::Timestamp(timestamp) => {
            let pos = try_get_sun_position(SunPositionInput {
                latitude: lat,
                longitude: lon,
                timestamp,
            })
            .map_err(Failure::malformed)?;
            Ok(ResolvedSun {
                sun: SunAngles {
                    altitude_rad: pos.altitude,
                    azimuth_rad: pos.azimuth,
                },
                earth_sun_distance_au: pos.earth_sun_distance_au,
                timestamp_ms: Some(timestamp),
            })
        }
    }
}

/// Resolve [`When`] to geometric solar angles at `observer`.
pub fn resolve_sun(observer: &Observer, when: When) -> OpenSunResult<SunAngles> {
    Ok(resolve_sun_at_coords(observer.lon, observer.lat, when)?.sun)
}

pub(crate) fn observer_position_and_ground(
    scene: &Scene,
    observer: &Observer,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<(Vec3, f64)> {
    validate_observer(observer)?;
    validate_lon_lat(scene.origin.lon, scene.origin.lat, "scene.origin")?;
    let ground = ground_elevation(terrain, observer.lon, observer.lat)?;
    let enu = lon_lat_to_enu(
        LonLatDeg {
            lon: scene.origin.lon,
            lat: scene.origin.lat,
        },
        LonLatDeg {
            lon: observer.lon,
            lat: observer.lat,
        },
    );
    Ok((
        Vec3 {
            e: enu.e,
            n: enu.n,
            u: ground + observer.height_above_ground,
        },
        ground,
    ))
}

/// Observer position in the scene ENU frame with vertical datum resolved.
pub fn observer_position(
    scene: &Scene,
    observer: &Observer,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<Vec3> {
    Ok(observer_position_and_ground(scene, observer, terrain)?.0)
}

pub(crate) struct SampleContext<'a> {
    pub prepared: &'a PreparedScene,
    pub origin: Vec3,
    pub ground_m: f64,
    pub observer: &'a Observer,
    pub terrain: Option<&'a TerrainInput>,
}

/// Core per-sample visibility evaluation returning ONLY sample-specific limitations
/// (terrain horizon truncation and hit vegetation phenology caveats), avoiding per-sample
/// cloning of `prepared.limitations` inside temporal loops. When `include_occlusion_ids` is
/// `false`, skips allocating obstacle ID strings and short-circuits building tests on first hit.
pub(crate) fn visibility_sample_only(
    ctx: &SampleContext<'_>,
    resolved: ResolvedSun,
    svf: (f64, f64),
    include_occlusion_ids: bool,
) -> OpenSunResult<PointVisibility> {
    let prepared = ctx.prepared;
    let origin = ctx.origin;
    let ground_m = ctx.ground_m;
    let observer = ctx.observer;
    let terrain = ctx.terrain;
    let sun = resolved.sun;
    let cos_inc = surface_cos_incidence(sun.altitude_rad, sun.azimuth_rad, observer.surface)
        .map_err(Failure::malformed)?;
    let elevation_metres = ground_m.max(0.0);
    let linke_turbidity = observer.linke_turbidity.unwrap_or(DEFAULT_LINKE_TURBIDITY);
    let (svf_h, svf_s) = svf;

    let finish = |occlusion: Occlusion,
                  attenuation: f64,
                  sample_limitations: Vec<Failure>|
     -> OpenSunResult<PointVisibility> {
        let gti = global_tilted_irradiance(GlobalTiltedIrradianceInput {
            altitude_rad: sun.altitude_rad,
            azimuth_rad: sun.azimuth_rad,
            attenuation,
            surface: observer.surface,
            svf_horizontal: svf_h,
            svf_surface: svf_s,
            albedo: DEFAULT_ALBEDO,
            earth_sun_distance_au: resolved.earth_sun_distance_au,
            elevation_metres,
            linke_turbidity,
        })
        .map_err(Failure::malformed)?;
        let self_shaded = observer.surface.is_some_and(|s| s.tilt_rad > 0.0)
            && gti.cos_incidence <= SELF_SHADE_COS_EPS;
        Ok(PointVisibility {
            sunny: sun.altitude_rad > 0.0
                && !self_shaded
                && attenuation >= SUNNY_TRANSMISSION_THRESHOLD,
            attenuation,
            sun,
            occlusion,
            cos_incidence: gti.cos_incidence,
            dni_wm2: gti.dni_wm2,
            direct_irradiance_wm2: gti.poa_direct_wm2,
            ghi_wm2: gti.ghi_wm2,
            dhi_wm2: gti.dhi_wm2,
            diffuse_irradiance_wm2: gti.poa_diffuse_wm2,
            reflected_irradiance_wm2: gti.poa_reflected_wm2,
            gti_wm2: gti.gti_wm2,
            limitations: sample_limitations,
        })
    };

    if sun.altitude_rad <= 0.0 {
        return finish(Occlusion::SunBelowHorizon, 0.0, Vec::new());
    }

    if observer.surface.is_some_and(|s| s.tilt_rad > 0.0) && cos_inc <= SELF_SHADE_COS_EPS {
        return finish(
            Occlusion::SurfaceSelfShaded {
                cos_incidence: cos_inc,
            },
            0.0,
            Vec::new(),
        );
    }

    let mut sample_limitations = Vec::new();

    if let Some(t) = terrain {
        let mut opts = HorizonMarchOptions::new(
            observer.lon,
            observer.lat,
            observer.height_above_ground,
            sun.azimuth_rad,
        );
        if let Some(step) = t.step_metres {
            opts.step_metres = step;
        }
        if let Some(max_dist) = t.max_distance_metres {
            opts.max_distance_metres = max_dist;
        }
        let horizon = march_terrain_horizon(&t.grid, &opts)?;
        if let Some(trunc) = horizon.truncation.clone() {
            sample_limitations.push(trunc);
        }
        if is_sun_blocked_by_terrain(&horizon, sun.altitude_rad) {
            return finish(
                Occlusion::Terrain {
                    horizon_altitude_rad: horizon.horizon_altitude_rad,
                },
                0.0,
                sample_limitations,
            );
        }
    }

    let dir = sun_direction_enu(sun);
    let accel = prepared.accel();
    let ray = RayAccel::new(origin, dir);
    if include_occlusion_ids {
        if let Some(b_idx) = accel.buildings.first_index_hit(&prepared.buildings, &ray) {
            return finish(
                Occlusion::Building {
                    obstacle_id: prepared.buildings[b_idx].id.clone(),
                },
                0.0,
                sample_limitations,
            );
        }
    } else if accel.buildings.any_hit(&prepared.buildings, &ray) {
        return finish(Occlusion::Clear, 0.0, sample_limitations);
    }

    if prepared.vegetation.is_empty() {
        return finish(Occlusion::Clear, 1.0, sample_limitations);
    }

    let mut hit_veg_indices = Vec::new();
    accel
        .vegetation
        .collect_hits(&prepared.vegetation, &ray, &mut hit_veg_indices);

    let mut hit_ids = Vec::new();
    let mut hit_any = false;
    let mut attenuation = 1.0;
    for v_idx in hit_veg_indices {
        let v = &prepared.vegetation[v_idx];
        let (eff, phenology_lim) = resolve_obstacle_transmission(v, resolved.timestamp_ms);
        if eff >= 1.0 {
            continue;
        }
        if let Some(lim) = phenology_lim {
            sample_limitations.push(lim);
        }
        hit_any = true;
        if include_occlusion_ids {
            hit_ids.push(v.id.clone());
        }
        attenuation *= eff;
    }

    if hit_any {
        finish(
            if include_occlusion_ids {
                Occlusion::Vegetation {
                    obstacle_ids: hit_ids,
                }
            } else {
                Occlusion::Clear
            },
            attenuation,
            sample_limitations,
        )
    } else {
        finish(Occlusion::Clear, 1.0, sample_limitations)
    }
}

/// Evaluate visibility against an already-prepared scene and observer ENU origin.
pub fn visibility_at(
    prepared: &PreparedScene,
    origin: Vec3,
    ground_m: f64,
    observer: &Observer,
    when: When,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<PointVisibility> {
    validate_observer(observer)?;
    if !ground_m.is_finite() {
        return Err(Failure::malformed(format!(
            "ground_m must be finite metres, got {ground_m}"
        )));
    }
    let resolved = resolve_sun_at_coords(observer.lon, observer.lat, when)?;
    let svf = sky_view_with_prepared(
        prepared,
        origin,
        observer,
        resolved.timestamp_ms,
        SkyViewOptions::default(),
        terrain,
    )?;
    let mut result = visibility_sample_only(
        &SampleContext {
            prepared,
            origin,
            ground_m,
            observer,
            terrain,
        },
        resolved,
        (svf.svf_horizontal, svf.svf_surface),
        true,
    )?;
    let mut full_limitations = prepared.limitations.clone();
    full_limitations.extend(result.limitations);
    result.limitations = full_limitations;
    Ok(result)
}

/// Authoritative CPU point sun visibility and clear-sky direct POA irradiance.
pub fn point_sun_visibility(
    scene: &Scene,
    observer: &Observer,
    when: When,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<PointVisibility> {
    validate_observer(observer)?;
    let resolved = resolve_sun_at_coords(observer.lon, observer.lat, when)?;
    let prepared = prepare_scene(scene, terrain)?;
    let (origin, ground_m) = observer_position_and_ground(scene, observer, terrain)?;
    let svf = sky_view_with_prepared(
        &prepared,
        origin,
        observer,
        resolved.timestamp_ms,
        SkyViewOptions::default(),
        terrain,
    )?;
    let mut result = visibility_sample_only(
        &SampleContext {
            prepared: &prepared,
            origin,
            ground_m,
            observer,
            terrain,
        },
        resolved,
        (svf.svf_horizontal, svf.svf_surface),
        true,
    )?;
    let mut full_limitations = prepared.limitations;
    full_limitations.extend(result.limitations);
    result.limitations = full_limitations;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{LEAF_OFF_TRANSMISSION, days_from_civil};
    use opensun_data_model::{
        BuildingObstacle, DataQualityIssue, DataQualityLevel, DataSourceRef, Footprint, Geometry,
        HeightQuality, PhenologyWindow, Position, SceneOrigin, Source, TerrainModel, TerrainRef,
        Transmission, VegetationObstacle, data_quality,
    };
    use opensun_geometry::{Vec2, enu_to_lon_lat};
    use opensun_solar::SurfaceOrientation;
    use opensun_terrain::{
        DemEncoding, DemTile, ElevationGrid, Tile, decode_dem_pixel, tile_key,
        tile_pixel_to_lon_lat,
    };
    use std::collections::BTreeMap;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    const ORIGIN: SceneOrigin = SceneOrigin { lon: 0.0, lat: 0.0 };
    const DEG: f64 = PI / 180.0;

    fn origin_ll() -> LonLatDeg {
        LonLatDeg {
            lon: ORIGIN.lon,
            lat: ORIGIN.lat,
        }
    }

    fn at(e: f64, n: f64) -> LonLatDeg {
        enu_to_lon_lat(origin_ll(), Vec2 { e, n })
    }

    fn rect(e0: f64, e1: f64, n0: f64, n1: f64) -> Vec<Position> {
        let corners = [(e0, n0), (e1, n0), (e1, n1), (e0, n1)];
        let mut ring: Vec<Position> = corners
            .into_iter()
            .map(|(e, n)| {
                let p = at(e, n);
                vec![p.lon, p.lat]
            })
            .collect();
        ring.push(ring[0].clone());
        ring
    }

    fn cube_scene() -> Scene {
        Scene {
            origin: ORIGIN,
            buildings: vec![BuildingObstacle {
                id: "cube".to_string(),
                footprint: Footprint::Polygon(vec![rect(-5.0, 5.0, -5.0, 5.0)]),
                base_height: 0.0,
                roof_height: 10.0,
                height_quality: HeightQuality::Surveyed,
                source: Source {
                    provider: "test".to_string(),
                    source_id: "cube".to_string(),
                },
                quality: None,
                height_method: None,
                roof: None,
                conflicts: None,
                merged_from: None,
            }],
            vegetation: vec![],
            terrain: None,
        }
    }

    fn sun_45_south() -> SunAngles {
        SunAngles {
            altitude_rad: FRAC_PI_4,
            azimuth_rad: PI,
        }
    }

    fn vis(scene: &Scene, e: f64, n: f64, height: f64, sun: SunAngles) -> PointVisibility {
        let p = at(e, n);
        point_sun_visibility(
            scene,
            &Observer::ground(p.lon, p.lat, height),
            When::Angles(sun),
            None,
        )
        .expect("visibility succeeded")
    }

    fn utc_ms(year: i32, month: u8, day: u8, hour: u8) -> f64 {
        (days_from_civil(year, month, day) as f64) * 86_400_000.0 + f64::from(hour) * 3_600_000.0
    }

    #[test]
    fn analytic_10m_cube_at_45_deg_due_south() {
        let scene = cube_scene();

        // Shaded 9 m north of the north wall (n = +14 m).
        let shaded_v = vis(&scene, 0.0, 14.0, 0.0, sun_45_south());
        assert!(!shaded_v.sunny);
        assert_eq!(
            shaded_v.occlusion,
            Occlusion::Building {
                obstacle_id: "cube".to_string()
            }
        );
        assert_eq!(shaded_v.attenuation, 0.0);
        assert_eq!(shaded_v.direct_irradiance_wm2, 0.0);

        // Lit 11 m north of the north wall (n = +16 m).
        let lit_v = vis(&scene, 0.0, 16.0, 0.0, sun_45_south());
        assert!(lit_v.sunny);
        assert_eq!(lit_v.occlusion, Occlusion::Clear);
        assert_eq!(lit_v.attenuation, 1.0);
        assert!(lit_v.dni_wm2 > 0.0);
        assert!((lit_v.direct_irradiance_wm2 - lit_v.dni_wm2 * FRAC_PI_4.sin()).abs() < 1e-9);

        // Bisect lit/shaded transition to n = 15 m.
        let mut shaded = 14.0;
        let mut lit = 16.0;
        for _ in 0..60 {
            let mid = 0.5 * (shaded + lit);
            if vis(&scene, 0.0, mid, 0.0, sun_45_south()).sunny {
                lit = mid;
            } else {
                shaded = mid;
            }
        }
        assert!((0.5 * (shaded + lit) - 15.0).abs() < 1e-6);

        // Point on the roof is lit; point just below the roof is shaded.
        let roof = vis(&scene, 0.0, 0.0, 10.0, sun_45_south());
        assert!(roof.sunny);
        assert_eq!(roof.occlusion, Occlusion::Clear);
        assert!(!vis(&scene, 0.0, 0.0, 9.0, sun_45_south()).sunny);
    }

    #[test]
    fn sun_below_horizon_angles_and_timestamp() {
        let scene = cube_scene();
        let night = SunAngles {
            altitude_rad: -0.2,
            azimuth_rad: PI,
        };
        for (e, n) in [(0.0, 14.0), (0.0, 16.0), (0.0, 0.0)] {
            let v = vis(&scene, e, n, 0.0, night);
            assert_eq!(v.occlusion, Occlusion::SunBelowHorizon);
            assert!(!v.sunny);
            assert_eq!(v.attenuation, 0.0);
            assert_eq!(v.dni_wm2, 0.0);
            assert_eq!(v.direct_irradiance_wm2, 0.0);
        }

        let p = at(0.0, 16.0);
        let r = point_sun_visibility(
            &scene,
            &Observer::ground(p.lon, p.lat, 0.0),
            When::Timestamp(utc_ms(2024, 3, 20, 0)),
            None,
        )
        .expect("timestamp visibility succeeded");
        assert_eq!(r.occlusion, Occlusion::SunBelowHorizon);
        assert!(r.sun.altitude_rad < 0.0);
    }

    fn canopy_obstacle(
        id: &str,
        direct: f64,
        ring: Vec<Position>,
        phenology: Option<PhenologyWindow>,
    ) -> VegetationObstacle {
        VegetationObstacle {
            id: id.to_string(),
            geometry: Geometry::Polygon(vec![ring]),
            base_height: 2.0,
            top_height: 10.0,
            transmission: Transmission { direct },
            phenology,
            source: Source {
                provider: "test".to_string(),
                source_id: id.to_string(),
            },
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        }
    }

    #[test]
    fn vegetation_attenuates_instead_of_blocking() {
        let canopy_scene = |id: &str, direct: f64| Scene {
            origin: ORIGIN,
            buildings: vec![],
            vegetation: vec![canopy_obstacle(
                id,
                direct,
                rect(-20.0, 20.0, -20.0, -1.0),
                None,
            )],
            terrain: None,
        };

        let v5 = vis(&canopy_scene("tree", 0.05), 0.0, 0.0, 0.0, sun_45_south());
        assert_eq!(
            v5.occlusion,
            Occlusion::Vegetation {
                obstacle_ids: vec!["tree".to_string()]
            }
        );
        assert!((v5.attenuation - 0.05).abs() < 1e-12);
        assert!(!v5.sunny);
        assert!(v5.attenuation < SUNNY_TRANSMISSION_THRESHOLD);

        let v100 = vis(&canopy_scene("tree", 1.0), 0.0, 0.0, 0.0, sun_45_south());
        assert_eq!(v100.occlusion, Occlusion::Clear);
        assert_eq!(v100.attenuation, 1.0);
        assert!(v100.sunny);

        let two = Scene {
            origin: ORIGIN,
            buildings: vec![],
            vegetation: vec![
                canopy_obstacle("b", 0.8, rect(-20.0, 20.0, -20.0, -1.0), None),
                canopy_obstacle("a", 0.8, rect(-20.0, 20.0, -20.0, -1.0), None),
            ],
            terrain: None,
        };
        let v_two = vis(&two, 0.0, 0.0, 0.0, sun_45_south());
        assert_eq!(
            v_two.occlusion,
            Occlusion::Vegetation {
                obstacle_ids: vec!["a".to_string(), "b".to_string()]
            }
        );
        assert!((v_two.attenuation - 0.64).abs() < 1e-12);
        assert!(v_two.sunny);
    }

    fn ridge_grid() -> ElevationGrid {
        const ZOOM: u32 = 16;
        const TILE_SIZE: u32 = 64;
        let n = f64::from(1_u32 << ZOOM);
        let x0 = (((ORIGIN.lon + 180.0) / 360.0) * n).floor() as i64;
        let lat_rad = ORIGIN.lat * DEG;
        let y0 =
            (((1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / PI) / 2.0) * n).floor() as i64;

        let mut tiles = BTreeMap::new();
        for dy in -1..=1 {
            for dx in -1..=1 {
                let tx = x0 + dx;
                let ty = y0 + dy;
                let mut heights = vec![0.0_f32; (TILE_SIZE * TILE_SIZE) as usize];
                for py in 0..TILE_SIZE {
                    for px in 0..TILE_SIZE {
                        let ll = tile_pixel_to_lon_lat(
                            Tile {
                                z: ZOOM,
                                x: tx,
                                y: ty,
                            },
                            px,
                            py,
                            TILE_SIZE,
                        );
                        let north = lon_lat_to_enu(origin_ll(), ll).n;
                        heights[(py * TILE_SIZE + px) as usize] =
                            if (150.0..=250.0).contains(&north) {
                                60.0
                            } else {
                                0.0
                            };
                    }
                }
                tiles.insert(
                    tile_key(tx, ty),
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
    fn terrain_horizon_and_dem_caveats() {
        let empty = Scene {
            origin: ORIGIN,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let terrain = TerrainInput {
            grid: ridge_grid(),
            step_metres: Some(10.0),
            max_distance_metres: Some(400.0),
        };
        let observer = Observer::ground(ORIGIN.lon, ORIGIN.lat, 1.5);

        // Blocks 10 deg sun in the ridge azimuth.
        let blocked = point_sun_visibility(
            &empty,
            &observer,
            When::Angles(SunAngles {
                altitude_rad: 10.0 * DEG,
                azimuth_rad: 0.0,
            }),
            Some(&terrain),
        )
        .expect("march succeeded");
        assert!(!blocked.sunny);
        match blocked.occlusion {
            Occlusion::Terrain {
                horizon_altitude_rad,
            } => assert!(horizon_altitude_rad / DEG > 15.0),
            other => panic!("expected Terrain occlusion, got {other:?}"),
        }

        // Does not block 30 deg sun.
        let high = point_sun_visibility(
            &empty,
            &observer,
            When::Angles(SunAngles {
                altitude_rad: 30.0 * DEG,
                azimuth_rad: 0.0,
            }),
            Some(&terrain),
        )
        .expect("march succeeded");
        assert!(high.sunny);
        assert_eq!(high.occlusion, Occlusion::Clear);

        // Does not block 10 deg sun due south.
        let south = point_sun_visibility(
            &empty,
            &observer,
            When::Angles(SunAngles {
                altitude_rad: 10.0 * DEG,
                azimuth_rad: PI,
            }),
            Some(&terrain),
        )
        .expect("march succeeded");
        assert!(south.sunny);
        assert_eq!(south.occlusion, Occlusion::Clear);

        // Fails on DEM hole rather than inventing flat ground.
        let holed = TerrainInput {
            grid: ElevationGrid {
                zoom: terrain.grid.zoom,
                tile_size: terrain.grid.tile_size,
                tiles: BTreeMap::new(),
            },
            ..terrain.clone()
        };
        let err = point_sun_visibility(
            &empty,
            &observer,
            When::Angles(sun_45_south()),
            Some(&holed),
        )
        .unwrap_err();
        assert_eq!(err.kind_str(), "data-limitation");

        // Missing-DEM limitation when no terrain is supplied.
        let no_dem = vis(&cube_scene(), 0.0, 16.0, 0.0, sun_45_south());
        assert!(
            no_dem
                .limitations
                .iter()
                .any(|l| l.kind_str() == "data-limitation" && l.detail().contains("no DEM"))
        );

        // Forwards DEM quality caveats.
        let caveat = "SYNTHETIC-CAVEAT: terrain surface model is unknown";
        let mut with_quality = cube_scene();
        with_quality.terrain = Some(TerrainRef {
            provider: "test".to_string(),
            dataset_id: "test-dem".to_string(),
            resolution_metres: 30.0,
            model: TerrainModel::Unknown,
            vertical_datum: None,
            version: None,
            quality: Some(data_quality(
                DataQualityLevel::Derived,
                DataSourceRef {
                    provider: "test".to_string(),
                    source_id: None,
                    dataset: None,
                    version: None,
                },
                vec![DataQualityIssue::CoarseTerrain],
                vec![caveat.to_string()],
            )),
        });
        let vq = point_sun_visibility(
            &with_quality,
            &observer,
            When::Angles(sun_45_south()),
            Some(&terrain),
        )
        .expect("ok");
        assert!(vq.limitations.iter().any(|l| l.detail() == caveat));

        // Derives DSM caveat when no quality block is present.
        let mut dsm_no_quality = cube_scene();
        dsm_no_quality.terrain = Some(TerrainRef {
            provider: "test".to_string(),
            dataset_id: "t".to_string(),
            resolution_metres: 30.0,
            model: TerrainModel::Dsm,
            vertical_datum: None,
            version: None,
            quality: None,
        });
        let vdsm = point_sun_visibility(
            &dsm_no_quality,
            &observer,
            When::Angles(sun_45_south()),
            Some(&terrain),
        )
        .expect("ok");
        assert!(
            vdsm.limitations
                .iter()
                .any(|l| l.detail().contains("surface model is DSM"))
        );

        // Bare-earth DTM is not caveated: limitations must be empty.
        let mut bare = cube_scene();
        bare.terrain = Some(TerrainRef {
            provider: "test".to_string(),
            dataset_id: "t".to_string(),
            resolution_metres: 30.0,
            model: TerrainModel::Dtm,
            vertical_datum: None,
            version: None,
            quality: None,
        });
        let vbare = point_sun_visibility(
            &bare,
            &observer,
            When::Angles(sun_45_south()),
            Some(&terrain),
        )
        .expect("ok");
        assert!(vbare.limitations.is_empty());

        // Terrarium 0 m decode sanity check.
        assert_eq!(decode_dem_pixel(DemEncoding::Terrarium, 128, 0, 0), 0.0);
    }

    #[test]
    fn determinism_across_repeated_runs_and_permuted_obstacles() {
        let base_cube = cube_scene().buildings.into_iter().next().unwrap();
        let mut acube = base_cube.clone();
        acube.id = "acube".to_string();

        let scene = Scene {
            origin: ORIGIN,
            buildings: vec![base_cube.clone(), acube.clone()],
            vegetation: vec![
                canopy_obstacle("t2", 0.4, rect(-20.0, 20.0, 20.0, 38.0), None),
                canopy_obstacle("t1", 0.9, rect(-20.0, 20.0, 20.0, 38.0), None),
            ],
            terrain: None,
        };
        let permuted = Scene {
            origin: ORIGIN,
            buildings: vec![acube, base_cube],
            vegetation: scene.vegetation.iter().rev().cloned().collect(),
            terrain: None,
        };

        let b1 = serde_json::to_string(&vis(&scene, 0.0, 14.0, 0.0, sun_45_south())).unwrap();
        let b2 = serde_json::to_string(&vis(&permuted, 0.0, 14.0, 0.0, sun_45_south())).unwrap();
        assert_eq!(b1, b2);
        let parsed_b: PointVisibility = serde_json::from_str(&b1).unwrap();
        assert_eq!(
            parsed_b.occlusion,
            Occlusion::Building {
                obstacle_id: "acube".to_string()
            }
        );

        let v1 = serde_json::to_string(&vis(&scene, 0.0, 40.0, 0.0, sun_45_south())).unwrap();
        let v1_repeat =
            serde_json::to_string(&vis(&scene, 0.0, 40.0, 0.0, sun_45_south())).unwrap();
        let v2 = serde_json::to_string(&vis(&permuted, 0.0, 40.0, 0.0, sun_45_south())).unwrap();
        assert_eq!(v1, v1_repeat);
        assert_eq!(v1, v2);
        let parsed_v: PointVisibility = serde_json::from_str(&v1).unwrap();
        assert_eq!(
            parsed_v.occlusion,
            Occlusion::Vegetation {
                obstacle_ids: vec!["t1".to_string(), "t2".to_string()]
            }
        );
        assert!((parsed_v.attenuation - 0.36).abs() < 1e-12);
    }

    #[test]
    fn phase3_phenology_nh_sh_and_angle_fallback() {
        // Observer at 45°N, 0°E; canopy covering a wide southern dome so noon sun hits it both summer and winter.
        let nh_origin = SceneOrigin {
            lon: 0.0,
            lat: 45.0,
        };
        let nh_ll = LonLatDeg {
            lon: nh_origin.lon,
            lat: nh_origin.lat,
        };
        let nh_rect = |e0: f64, e1: f64, n0: f64, n1: f64| -> Vec<Position> {
            let corners = [(e0, n0), (e1, n0), (e1, n1), (e0, n1)];
            let mut r: Vec<Position> = corners
                .into_iter()
                .map(|(e, n)| {
                    let p = enu_to_lon_lat(nh_ll, Vec2 { e, n });
                    vec![p.lon, p.lat]
                })
                .collect();
            r.push(r[0].clone());
            r
        };

        let nh_scene = Scene {
            origin: nh_origin,
            buildings: vec![],
            vegetation: vec![VegetationObstacle {
                id: "oak".to_string(),
                geometry: Geometry::Polygon(vec![nh_rect(-30.0, 30.0, -40.0, -1.0)]),
                base_height: 0.0,
                top_height: 30.0,
                transmission: Transmission { direct: 0.15 },
                phenology: Some(PhenologyWindow {
                    leaf_on_start: 105,
                    leaf_on_end: 290,
                }),
                source: Source {
                    provider: "test".to_string(),
                    source_id: "oak".to_string(),
                },
                kind: None,
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            }],
            terrain: None,
        };
        let nh_obs = Observer::ground(nh_origin.lon, nh_origin.lat, 1.5);

        // Leaf-on (2024-06-21T12:00Z, DOY 173): transmission 0.15 -> shaded, no phenology limitation.
        let summer = point_sun_visibility(
            &nh_scene,
            &nh_obs,
            When::Timestamp(utc_ms(2024, 6, 21, 12)),
            None,
        )
        .expect("summer ok");
        assert!((summer.attenuation - 0.15).abs() < 1e-12);
        assert!(!summer.sunny);
        assert!(
            !summer
                .limitations
                .iter()
                .any(|l| l.detail().contains("vegetation oak:"))
        );

        // Leaf-off (2024-01-15T12:00Z, DOY 15): bare-crown transmission 0.55 -> sunny, Konarska limitation.
        let winter = point_sun_visibility(
            &nh_scene,
            &nh_obs,
            When::Timestamp(utc_ms(2024, 1, 15, 12)),
            None,
        )
        .expect("winter ok");
        assert!((winter.attenuation - LEAF_OFF_TRANSMISSION).abs() < 1e-12);
        assert!(winter.sunny);
        assert!(winter.limitations.iter().any(|l| {
            l.detail()
                == "vegetation oak: evaluated outside leaf-on window [105, 290); assumed bare-crown transmission 0.55 (Konarska et al. 2014)"
        }));

        // Explicit angles carry no calendar date -> falls back to leaf-on transmission with explicit caveat.
        let angle_fallback =
            point_sun_visibility(&nh_scene, &nh_obs, When::Angles(sun_45_south()), None)
                .expect("angles ok");
        assert!((angle_fallback.attenuation - 0.15).abs() < 1e-12);
        assert!(angle_fallback.limitations.iter().any(|l| {
            l.detail()
                == "vegetation oak: sun angles carry no calendar date, so phenology [105, 290) could not be evaluated and leaf-on transmission 0.15 was used"
        }));

        // Southern Hemisphere wrapped phenology [274, 121) at 35°S, 0°E (sun transits in the NORTH).
        let sh_origin = SceneOrigin {
            lon: 0.0,
            lat: -35.0,
        };
        let sh_ll = LonLatDeg {
            lon: sh_origin.lon,
            lat: sh_origin.lat,
        };
        let sh_ring: Vec<Position> = {
            let corners = [(-30.0, 1.0), (30.0, 1.0), (30.0, 40.0), (-30.0, 40.0)];
            let mut r: Vec<Position> = corners
                .into_iter()
                .map(|(e, n)| {
                    let p = enu_to_lon_lat(sh_ll, Vec2 { e, n });
                    vec![p.lon, p.lat]
                })
                .collect();
            r.push(r[0].clone());
            r
        };
        let sh_scene = Scene {
            origin: sh_origin,
            buildings: vec![],
            vegetation: vec![VegetationObstacle {
                id: "jacaranda".to_string(),
                geometry: Geometry::Polygon(vec![sh_ring]),
                base_height: 0.0,
                top_height: 35.0,
                transmission: Transmission { direct: 0.2 },
                phenology: Some(PhenologyWindow {
                    leaf_on_start: 274,
                    leaf_on_end: 121,
                }),
                source: Source {
                    provider: "test".to_string(),
                    source_id: "jac".to_string(),
                },
                kind: None,
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            }],
            terrain: None,
        };
        let sh_obs = Observer::ground(sh_origin.lon, sh_origin.lat, 1.5);

        let sh_summer = point_sun_visibility(
            &sh_scene,
            &sh_obs,
            When::Timestamp(utc_ms(2024, 1, 15, 12)),
            None,
        )
        .expect("SH summer ok");
        assert!((sh_summer.attenuation - 0.2).abs() < 1e-12);
        assert!(
            !sh_summer
                .limitations
                .iter()
                .any(|l| l.detail().contains("jacaranda"))
        );

        let sh_winter = point_sun_visibility(
            &sh_scene,
            &sh_obs,
            When::Timestamp(utc_ms(2024, 7, 15, 12)),
            None,
        )
        .expect("SH winter ok");
        assert!((sh_winter.attenuation - LEAF_OFF_TRANSMISSION).abs() < 1e-12);
        assert!(sh_winter.limitations.iter().any(|l| {
            l.detail()
                == "vegetation jacaranda: evaluated outside leaf-on window [274, 121); assumed bare-crown transmission 0.55 (Konarska et al. 2014)"
        }));
    }

    #[test]
    fn phase3_oriented_surface_self_shading_and_poa_irradiance() {
        let empty = Scene {
            origin: ORIGIN,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let sun = SunAngles {
            altitude_rad: 30.0 * DEG,
            azimuth_rad: PI, // due south
        };

        // Vertical north-facing wall is self-shaded when sun is in the south.
        let north_wall = Observer {
            lon: 0.0,
            lat: 0.0,
            height_above_ground: 2.0,
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_2,
                azimuth_rad: 0.0,
            }),
            linke_turbidity: None,
        };
        let v_north =
            point_sun_visibility(&empty, &north_wall, When::Angles(sun), None).expect("north ok");
        assert!(!v_north.sunny);
        assert_eq!(v_north.attenuation, 0.0);
        assert!(v_north.cos_incidence < 0.0);
        assert!(v_north.dni_wm2 > 0.0);
        assert_eq!(v_north.direct_irradiance_wm2, 0.0);
        assert!(matches!(
            v_north.occlusion,
            Occlusion::SurfaceSelfShaded { cos_incidence } if (cos_incidence + (30.0 * DEG).cos()).abs() < 1e-12
        ));

        // Vertical south-facing wall receives DNI * cos(30 deg).
        let south_wall = Observer {
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_2,
                azimuth_rad: PI,
            }),
            ..north_wall
        };
        let v_south =
            point_sun_visibility(&empty, &south_wall, When::Angles(sun), None).expect("south ok");
        assert!(v_south.sunny);
        assert_eq!(v_south.occlusion, Occlusion::Clear);
        assert!((v_south.cos_incidence - (30.0 * DEG).cos()).abs() < 1e-12);
        assert!(
            (v_south.direct_irradiance_wm2 - v_south.dni_wm2 * (30.0 * DEG).cos()).abs() < 1e-9
        );

        // Higher Linke turbidity lowers clear-sky DNI.
        let hazy_wall = Observer {
            linke_turbidity: Some(5.5),
            ..south_wall
        };
        let v_hazy =
            point_sun_visibility(&empty, &hazy_wall, When::Angles(sun), None).expect("hazy ok");
        assert!(v_hazy.dni_wm2 < v_south.dni_wm2);

        // Validation rejects invalid observer inputs.
        assert!(
            point_sun_visibility(
                &empty,
                &Observer::ground(181.0, 0.0, 1.0),
                When::Angles(sun),
                None
            )
            .is_err()
        );
        assert!(
            point_sun_visibility(
                &empty,
                &Observer::ground(0.0, -91.0, 1.0),
                When::Angles(sun),
                None
            )
            .is_err()
        );
        assert!(
            point_sun_visibility(
                &empty,
                &Observer {
                    linke_turbidity: Some(0.5),
                    ..south_wall
                },
                When::Angles(sun),
                None
            )
            .is_err()
        );
        assert!(
            point_sun_visibility(
                &empty,
                &Observer {
                    surface: Some(SurfaceOrientation {
                        tilt_rad: -0.1,
                        azimuth_rad: 0.0
                    }),
                    ..south_wall
                },
                When::Angles(sun),
                None
            )
            .is_err()
        );
    }

    #[test]
    fn lod2_gabled_roof_visibility_and_hay_davies_gti_invariants() {
        use opensun_data_model::{RoofResult, RoofShape};

        // 1. Unobstructed horizontal GTI closure: gti_wm2 == ghi_wm2.
        let empty = Scene {
            origin: ORIGIN,
            buildings: vec![],
            vegetation: vec![],
            terrain: None,
        };
        let open_vis = vis(&empty, 0.0, 0.0, 0.0, sun_45_south());
        assert!(open_vis.ghi_wm2 > 500.0);
        assert!(open_vis.dhi_wm2 > 20.0);
        assert_eq!(open_vis.reflected_irradiance_wm2, 0.0);
        assert!((open_vis.gti_wm2 - open_vis.ghi_wm2).abs() < 1e-11);

        // 2. Shaded point (north of 10 m cube) has 0 direct beam, yet positive diffuse/GTI!
        let cube = cube_scene();
        let shaded = vis(&cube, 0.0, 8.0, 0.0, sun_45_south());
        assert!(!shaded.sunny);
        assert_eq!(shaded.direct_irradiance_wm2, 0.0);
        assert!(shaded.diffuse_irradiance_wm2 > 10.0);
        assert!(
            (shaded.gti_wm2 - (shaded.diffuse_irradiance_wm2 + shaded.reflected_irradiance_wm2))
                .abs()
                < 1e-12
        );
        assert!(shaded.gti_wm2 > 10.0 && shaded.gti_wm2 < open_vis.gti_wm2);

        //Shaded tilted south wall also gets positive ground-reflected + sky diffuse irradiance.
        let p_wall = at(0.0, 8.0);
        let shaded_wall = point_sun_visibility(
            &cube,
            &Observer {
                lon: p_wall.lon,
                lat: p_wall.lat,
                height_above_ground: 1.5,
                surface: Some(SurfaceOrientation {
                    tilt_rad: FRAC_PI_2,
                    azimuth_rad: PI,
                }),
                linke_turbidity: None,
            },
            When::Angles(sun_45_south()),
            None,
        )
        .expect("shaded wall ok");
        assert_eq!(shaded_wall.direct_irradiance_wm2, 0.0);
        assert!(shaded_wall.diffuse_irradiance_wm2 > 0.0);
        assert!(shaded_wall.reflected_irradiance_wm2 > 0.0);
        assert!(
            (shaded_wall.gti_wm2
                - (shaded_wall.diffuse_irradiance_wm2 + shaded_wall.reflected_irradiance_wm2))
                .abs()
                < 1e-12
        );

        // 3. 3D LoD2 gabled roof: 10 m x 10 m [-5..5] x [-5..5], eaves = 3.0 m, E-W ridge at n = 0, z = 9.0 m.
        let ring_3d = |pts: &[(f64, f64, f64)]| -> Vec<Position> {
            let mut r: Vec<Position> = pts
                .iter()
                .map(|&(e, n, z)| {
                    let ll = at(e, n);
                    vec![ll.lon, ll.lat, z]
                })
                .collect();
            r.push(r[0].clone());
            r
        };
        let south_slope = ring_3d(&[
            (-5.0, -5.0, 3.0),
            (5.0, -5.0, 3.0),
            (5.0, 0.0, 9.0),
            (-5.0, 0.0, 9.0),
        ]);
        let north_slope = ring_3d(&[
            (5.0, 5.0, 3.0),
            (-5.0, 5.0, 3.0),
            (-5.0, 0.0, 9.0),
            (5.0, 0.0, 9.0),
        ]);

        let mut gabled_scene = cube_scene();
        gabled_scene.buildings[0].id = "gabled".to_string();
        gabled_scene.buildings[0].roof_height = 3.0;
        gabled_scene.buildings[0].roof = Some(RoofResult {
            shape: RoofShape::Gabled,
            ridge_height: Some(9.0),
            quality: data_quality(
                DataQualityLevel::Authoritative,
                DataSourceRef::new("cityjson", Some("gabled".to_string())),
                vec![],
                vec![],
            ),
            faces_3d: vec![vec![south_slope], vec![north_slope]],
        });

        // Flat 3 m eaves at n = +5 only shades to n = 8.0 m at 45° south sun,
        // whereas 9 m ridge at n = 0 shades to n = 9.0 m!
        let v_ridge_shaded = vis(&gabled_scene, 0.0, 8.6, 0.0, sun_45_south());
        assert!(!v_ridge_shaded.sunny);
        assert_eq!(
            v_ridge_shaded.occlusion,
            Occlusion::Building {
                obstacle_id: "gabled".to_string()
            }
        );
        let v_ridge_lit = vis(&gabled_scene, 0.0, 9.4, 0.0, sun_45_south());
        assert!(v_ridge_lit.sunny);
        assert_eq!(v_ridge_lit.occlusion, Occlusion::Clear);

        // Due-West 45° sun (`azimuth = 3π/2`): East gable curtain apex shades (13.5, 0.0) while flank (11.0, 4.0) is lit!
        let sun_45_west = SunAngles {
            altitude_rad: FRAC_PI_4,
            azimuth_rad: 3.0 * FRAC_PI_2,
        };
        let v_apex = vis(&gabled_scene, 13.5, 0.0, 0.0, sun_45_west);
        assert!(!v_apex.sunny);
        assert_eq!(
            v_apex.occlusion,
            Occlusion::Building {
                obstacle_id: "gabled".to_string()
            }
        );
        let v_flank = vis(&gabled_scene, 11.0, 4.0, 0.0, sun_45_west);
        assert!(v_flank.sunny);
        assert_eq!(v_flank.occlusion, Occlusion::Clear);
    }
}
