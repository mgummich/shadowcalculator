//! Hemispherical Sky View Factor (SVF) via deterministic stratified sky-dome ray casting.

use crate::exposure::LimitationCollector;
use crate::scene::{
    LEAF_OFF_TRANSMISSION, Observer, PreparedScene, TerrainInput, prepare_scene,
    resolve_obstacle_transmission, validate_observer,
};
use crate::visibility::{SunAngles, observer_position_and_ground, sun_direction_enu};
use opensun_data_model::{Failure, OpenSunResult, Scene};
use opensun_geometry::{RayHit, Vec3, ray_vs_prism, ray_vs_roof_mesh};
use opensun_solar::surface_cos_incidence;
use opensun_terrain::{HorizonMarchOptions, march_terrain_horizon};
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, PI};

/// Stratified hemispherical sky-dome discretization options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyViewOptions {
    pub azimuth_divisions: usize,
    pub altitude_divisions: usize,
}

impl Default for SkyViewOptions {
    fn default() -> Self {
        Self {
            azimuth_divisions: 36,
            altitude_divisions: 9,
        }
    }
}

/// Hemispherical horizontal and oriented-surface sky view factors plus ground view factor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyViewResult {
    pub svf_horizontal: f64,
    pub svf_surface: f64,
    pub ground_view_factor: f64,
    pub azimuth_divisions: usize,
    pub altitude_divisions: usize,
    pub limitations: Vec<Failure>,
}

#[derive(Debug, Clone, Copy)]
enum PhenologyEval<'a> {
    AtTimestamp(Option<f64>),
    LeafOnMask(&'a [bool]),
}

fn validate_svf_options(options: SkyViewOptions) -> OpenSunResult<()> {
    if options.azimuth_divisions == 0 || options.altitude_divisions == 0 {
        return Err(Failure::malformed(format!(
            "SkyViewOptions divisions must be > 0, got {} azimuth x {} altitude",
            options.azimuth_divisions, options.altitude_divisions
        )));
    }
    Ok(())
}

fn building_blocks_ray(prepared: &PreparedScene, origin: Vec3, dir: Vec3) -> bool {
    for b in &prepared.buildings {
        if b.prisms
            .iter()
            .any(|prism| matches!(ray_vs_prism(origin, dir, prism), RayHit::Hit { .. }))
        {
            return true;
        }
        if let Some((mesh, eaves_u)) = &b.roof_mesh
            && matches!(
                ray_vs_roof_mesh(origin, dir, mesh, *eaves_u),
                RayHit::Hit { .. }
            )
        {
            return true;
        }
    }
    false
}

fn sky_view_core(
    prepared: &PreparedScene,
    origin: Vec3,
    observer: &Observer,
    phenology_eval: PhenologyEval<'_>,
    options: SkyViewOptions,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<SkyViewResult> {
    validate_observer(observer)?;
    validate_svf_options(options)?;
    if let PhenologyEval::AtTimestamp(Some(ts)) = phenology_eval
        && !ts.is_finite()
    {
        return Err(Failure::malformed(format!(
            "timestamp_ms must be finite UTC epoch milliseconds, got {ts}"
        )));
    }

    let n_az = options.azimuth_divisions;
    let n_alt = options.altitude_divisions;
    let n_az_f = n_az as f64;
    let n_alt_f = n_alt as f64;

    let mut alt_mids = Vec::with_capacity(n_alt);
    let mut alt_cos = Vec::with_capacity(n_alt);
    let mut band_weights_h = Vec::with_capacity(n_alt);
    for j in 0..n_alt {
        let alt0 = (j as f64) * FRAC_PI_2 / n_alt_f;
        let alt1 = ((j + 1) as f64) * FRAC_PI_2 / n_alt_f;
        let alt_mid = 0.5 * (alt0 + alt1);
        alt_mids.push(alt_mid);
        alt_cos.push(alt_mid.cos());
        band_weights_h.push((alt1.sin().powi(2) - alt0.sin().powi(2)) / n_az_f);
    }

    let veg_trans: Vec<f64> = prepared
        .vegetation
        .iter()
        .enumerate()
        .map(|(v_idx, v)| match phenology_eval {
            PhenologyEval::AtTimestamp(ts) => resolve_obstacle_transmission(v, ts).0,
            PhenologyEval::LeafOnMask(mask) => {
                let leaf_on = mask.get(v_idx).copied().unwrap_or(true);
                if v.phenology.is_some() && !leaf_on {
                    v.transmission.max(LEAF_OFF_TRANSMISSION)
                } else {
                    v.transmission
                }
            }
        })
        .collect();
    let mut veg_hit = vec![false; prepared.vegetation.len()];

    let mut collector = LimitationCollector::default();
    collector.record_all(prepared.limitations.iter().cloned());

    let tilt = observer.surface.map_or(0.0, |s| s.tilt_rad);
    let mut raw_h = 0.0_f64;
    let mut norm_h = 0.0_f64;
    let mut raw_s = 0.0_f64;
    let mut norm_s = 0.0_f64;

    for i in 0..n_az {
        let az = ((i as f64) + 0.5) * (2.0 * PI) / n_az_f;
        let horizon_alt = if let Some(t) = terrain {
            let mut h_opts = HorizonMarchOptions::new(
                observer.lon,
                observer.lat,
                observer.height_above_ground,
                az,
            );
            if let Some(step) = t.step_metres {
                h_opts.step_metres = step;
            }
            if let Some(max_dist) = t.max_distance_metres {
                h_opts.max_distance_metres = max_dist;
            }
            let horizon = march_terrain_horizon(&t.grid, &h_opts)?;
            if let Some(trunc) = horizon.truncation {
                collector.record(trunc);
            }
            Some(horizon.horizon_altitude_rad)
        } else {
            None
        };

        for j in 0..n_alt {
            let alt_mid = alt_mids[j];
            let w_h = band_weights_h[j];
            let tau = if horizon_alt.is_some_and(|h_alt| alt_mid <= h_alt) {
                0.0
            } else {
                let dir = sun_direction_enu(SunAngles {
                    altitude_rad: alt_mid,
                    azimuth_rad: az,
                });
                if building_blocks_ray(prepared, origin, dir) {
                    0.0
                } else {
                    let mut att = 1.0;
                    for (v_idx, v) in prepared.vegetation.iter().enumerate() {
                        let eff = veg_trans[v_idx];
                        if eff >= 1.0 {
                            continue;
                        }
                        if v.prisms.iter().any(|prism| {
                            matches!(ray_vs_prism(origin, dir, prism), RayHit::Hit { .. })
                        }) {
                            veg_hit[v_idx] = true;
                            att *= eff;
                        }
                    }
                    att
                }
            };

            raw_h += tau * w_h;
            norm_h += w_h;

            if tilt > 0.0 {
                let cos_inc = surface_cos_incidence(alt_mid, az, observer.surface)
                    .map_err(Failure::malformed)?;
                let w_s = cos_inc.max(0.0) * alt_cos[j];
                raw_s += tau * w_s;
                norm_s += w_s;
            }
        }
    }

    if let PhenologyEval::AtTimestamp(ts) = phenology_eval {
        for (v_idx, &was_hit) in veg_hit.iter().enumerate() {
            if was_hit
                && let (_, Some(lim)) =
                    resolve_obstacle_transmission(&prepared.vegetation[v_idx], ts)
            {
                collector.record(lim);
            }
        }
    }

    let svf_horizontal = if norm_h > 0.0 {
        (raw_h / norm_h).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let unobstructed_surface = (0.5 * (1.0 + tilt.cos())).clamp(0.0, 1.0);
    let svf_surface = if tilt == 0.0 {
        svf_horizontal
    } else if norm_s > 0.0 {
        (unobstructed_surface * (raw_s / norm_s)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ground_view_factor = (1.0 - unobstructed_surface).clamp(0.0, 1.0);

    Ok(SkyViewResult {
        svf_horizontal,
        svf_surface,
        ground_view_factor,
        azimuth_divisions: n_az,
        altitude_divisions: n_alt,
        limitations: collector.finish(n_az),
    })
}

pub(crate) fn sky_view_with_prepared(
    prepared: &PreparedScene,
    origin: Vec3,
    observer: &Observer,
    timestamp_ms: Option<f64>,
    options: SkyViewOptions,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<SkyViewResult> {
    sky_view_core(
        prepared,
        origin,
        observer,
        PhenologyEval::AtTimestamp(timestamp_ms),
        options,
        terrain,
    )
}

pub(crate) fn sky_view_with_leaf_mask(
    prepared: &PreparedScene,
    origin: Vec3,
    observer: &Observer,
    leaf_on_mask: &[bool],
    options: SkyViewOptions,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<(f64, f64)> {
    let res = sky_view_core(
        prepared,
        origin,
        observer,
        PhenologyEval::LeafOnMask(leaf_on_mask),
        options,
        terrain,
    )?;
    Ok((res.svf_horizontal, res.svf_surface))
}

/// Evaluate hemispherical horizontal and tilted-surface Sky View Factors (SVF) at `observer`.
pub fn sky_view_factor(
    scene: &Scene,
    observer: &Observer,
    timestamp_ms: Option<f64>,
    options: Option<SkyViewOptions>,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<SkyViewResult> {
    validate_observer(observer)?;
    let opts = options.unwrap_or_default();
    validate_svf_options(opts)?;
    let prepared = prepare_scene(scene, terrain)?;
    let (origin, _) = observer_position_and_ground(scene, observer, terrain)?;
    sky_view_with_prepared(&prepared, origin, observer, timestamp_ms, opts, terrain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::days_from_civil;
    use opensun_data_model::{
        BuildingObstacle, Footprint, Geometry, HeightQuality, PhenologyWindow, Position,
        SceneOrigin, Source, Transmission, VegetationObstacle,
    };
    use opensun_geometry::{LonLatDeg, Vec2, enu_to_lon_lat};
    use opensun_solar::SurfaceOrientation;
    use std::f64::consts::FRAC_PI_4;

    const ORIGIN: SceneOrigin = SceneOrigin { lon: 0.0, lat: 0.0 };

    fn rect(e0: f64, e1: f64, n0: f64, n1: f64) -> Vec<Position> {
        let origin_ll = LonLatDeg {
            lon: ORIGIN.lon,
            lat: ORIGIN.lat,
        };
        let corners = [(e0, n0), (e1, n0), (e1, n1), (e0, n1)];
        let mut ring: Vec<Position> = corners
            .into_iter()
            .map(|(e, n)| {
                let p = enu_to_lon_lat(origin_ll, Vec2 { e, n });
                vec![p.lon, p.lat]
            })
            .collect();
        ring.push(ring[0].clone());
        ring
    }

    fn wall_building(
        id: &str,
        e0: f64,
        e1: f64,
        n0: f64,
        n1: f64,
        height: f64,
    ) -> BuildingObstacle {
        BuildingObstacle {
            id: id.to_string(),
            footprint: Footprint::Polygon(vec![rect(e0, e1, n0, n1)]),
            base_height: 0.0,
            roof_height: height,
            height_quality: HeightQuality::Surveyed,
            source: Source {
                provider: "test".to_string(),
                source_id: id.to_string(),
            },
            quality: None,
            height_method: None,
            roof: None,
            conflicts: None,
            merged_from: None,
        }
    }

    #[test]
    fn empty_sky_horizontal_and_vertical_wall_exact_svf_and_invalid_options() {
        let empty = Scene {
            origin: ORIGIN,
            buildings: Vec::new(),
            vegetation: Vec::new(),
            terrain: None,
        };

        let horiz = sky_view_factor(&empty, &Observer::ground(0.0, 0.0, 1.5), None, None, None)
            .expect("empty horizontal svf");
        assert_eq!(horiz.svf_horizontal, 1.0);
        assert_eq!(horiz.svf_surface, 1.0);
        assert_eq!(horiz.ground_view_factor, 0.0);
        assert_eq!(horiz.azimuth_divisions, 36);
        assert_eq!(horiz.altitude_divisions, 9);

        let vertical_wall = Observer {
            lon: 0.0,
            lat: 0.0,
            height_above_ground: 2.0,
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_2,
                azimuth_rad: PI,
            }),
            linke_turbidity: None,
        };
        let wall_svf =
            sky_view_factor(&empty, &vertical_wall, None, None, None).expect("empty wall svf");
        assert_eq!(wall_svf.svf_horizontal, 1.0);
        assert_eq!(wall_svf.svf_surface, 0.5);
        assert_eq!(wall_svf.ground_view_factor, 0.5);

        let tilted_45 = Observer {
            surface: Some(SurfaceOrientation {
                tilt_rad: FRAC_PI_4,
                azimuth_rad: PI,
            }),
            ..vertical_wall
        };
        let roof_svf =
            sky_view_factor(&empty, &tilted_45, None, None, None).expect("empty 45 roof svf");
        assert!((roof_svf.svf_surface - 0.5 * (1.0 + FRAC_PI_4.cos())).abs() < 1e-12);
        assert!((roof_svf.svf_surface + roof_svf.ground_view_factor - 1.0).abs() < 1e-12);

        assert!(
            sky_view_factor(
                &empty,
                &Observer::ground(0.0, 0.0, 1.5),
                None,
                Some(SkyViewOptions {
                    azimuth_divisions: 0,
                    altitude_divisions: 9,
                }),
                None
            )
            .is_err()
        );
        assert!(
            sky_view_factor(
                &empty,
                &Observer::ground(0.0, 0.0, 1.5),
                None,
                Some(SkyViewOptions {
                    azimuth_divisions: 36,
                    altitude_divisions: 0,
                }),
                None
            )
            .is_err()
        );
    }

    #[test]
    fn symmetric_courtyard_of_four_walls_and_deciduous_seasonal_svf() {
        // Four long 10 m-tall walls at 10 m distance around (0, 0) block ~45 deg elevation ring:
        // analytic circular basin of radius R=10, height H=10 has SVF = cos^2(45°) = 0.5.
        let courtyard = Scene {
            origin: ORIGIN,
            buildings: vec![
                wall_building("north", -200.0, 200.0, 10.0, 20.0, 10.0),
                wall_building("south", -200.0, 200.0, -20.0, -10.0, 10.0),
                wall_building("east", 10.0, 20.0, -200.0, 200.0, 10.0),
                wall_building("west", -20.0, -10.0, -200.0, 200.0, 10.0),
            ],
            vegetation: Vec::new(),
            terrain: None,
        };
        let courtyard_svf = sky_view_factor(
            &courtyard,
            &Observer::ground(0.0, 0.0, 0.0),
            None,
            None,
            None,
        )
        .expect("courtyard svf");
        // Square courtyard is slightly wider at diagonals than circle R=10 (SVF slightly > 0.5, < 0.62).
        assert!(
            courtyard_svf.svf_horizontal > 0.45 && courtyard_svf.svf_horizontal < 0.65,
            "unexpected courtyard SVF {}",
            courtyard_svf.svf_horizontal
        );

        // Deciduous canopy overhead/south: winter bare-crown SVF > summer leaf-on SVF.
        let tree_scene = Scene {
            origin: ORIGIN,
            buildings: Vec::new(),
            vegetation: vec![VegetationObstacle {
                id: "deciduous-canopy".to_string(),
                geometry: Geometry::Polygon(vec![rect(-25.0, 25.0, -25.0, 25.0)]),
                base_height: 3.0,
                top_height: 14.0,
                transmission: Transmission { direct: 0.15 },
                phenology: Some(PhenologyWindow {
                    leaf_on_start: 105,
                    leaf_on_end: 290,
                }),
                source: Source {
                    provider: "test".to_string(),
                    source_id: "tree-1".to_string(),
                },
                kind: None,
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            }],
            terrain: None,
        };
        let obs = Observer::ground(0.0, 0.0, 1.5);
        let summer_ts = (days_from_civil(2024, 6, 21) as f64) * 86_400_000.0 + 43_200_000.0;
        let winter_ts = (days_from_civil(2024, 1, 15) as f64) * 86_400_000.0 + 43_200_000.0;

        let summer = sky_view_factor(&tree_scene, &obs, Some(summer_ts), None, None)
            .expect("summer tree svf");
        let winter = sky_view_factor(&tree_scene, &obs, Some(winter_ts), None, None)
            .expect("winter tree svf");

        assert!(summer.svf_horizontal < 0.35);
        assert!(
            winter.svf_horizontal > summer.svf_horizontal + 0.25,
            "expected winter SVF ({}) >> summer SVF ({})",
            winter.svf_horizontal,
            summer.svf_horizontal
        );
    }
}
