//! Instantaneous planar shadow projection in the scene ENU frame.

use crate::scene::{
    ObstacleClass, PreparedObstacle, TerrainInput, ground_elevation, prepare_scene,
    resolve_obstacle_transmission,
};
use crate::visibility::{SunAngles, When, resolve_sun_at_coords, sun_direction_enu};
use opensun_data_model::{Failure, OpenSunResult, Scene, SceneOrigin};
use opensun_geometry::{PrismShadow, project_prism_shadow};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObstacleShadow {
    pub obstacle_id: String,
    pub obstacle_class: ObstacleClass,
    pub transmission: f64,
    pub shadow: PrismShadow,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneShadows {
    pub sun: SunAngles,
    pub plane_height: f64,
    pub shadows: Vec<ObstacleShadow>,
    pub limitations: Vec<Failure>,
}

/// Borrowed options for [`projected_shadows_with_options`] so [`ElevationGrid`](opensun_terrain::ElevationGrid)
/// is never cloned needlessly.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProjectedShadowsOptions<'a> {
    pub plane_height: Option<f64>,
    pub terrain: Option<&'a TerrainInput>,
    pub at: Option<SceneOrigin>,
}

/// Project every obstacle in `scene` onto horizontal plane `u = plane_height`
/// (defaulting to ground elevation at `scene.origin`).
pub fn projected_shadows(
    scene: &Scene,
    when: When,
    plane_height: Option<f64>,
    terrain: Option<&TerrainInput>,
    at: Option<SceneOrigin>,
) -> OpenSunResult<SceneShadows> {
    if let Some(ph) = plane_height
        && !ph.is_finite()
    {
        return Err(Failure::malformed(format!(
            "plane_height must be finite metres, got {ph}"
        )));
    }

    let prepared = prepare_scene(scene, terrain)?;
    let origin_ground = ground_elevation(terrain, scene.origin.lon, scene.origin.lat)?;
    let resolved_plane_height = plane_height.unwrap_or(origin_ground);
    let where_origin = at.unwrap_or(scene.origin);
    let resolved_sun = resolve_sun_at_coords(where_origin.lon, where_origin.lat, when)?;
    let dir = sun_direction_enu(resolved_sun.sun);

    let mut limitation_map: BTreeMap<(&'static str, String), Failure> = BTreeMap::new();
    let mut record_limitation = |f: Failure| {
        limitation_map.insert((f.kind_str(), f.detail().to_string()), f);
    };
    for lim in prepared.limitations {
        record_limitation(lim);
    }

    let mut obstacles: Vec<&PreparedObstacle> = prepared
        .buildings
        .iter()
        .chain(prepared.vegetation.iter())
        .collect();
    obstacles.sort_by(|a, b| a.id.cmp(&b.id));

    let mut shadows = Vec::new();
    for o in obstacles {
        let transmission = match o.obstacle_class {
            ObstacleClass::Building => 0.0,
            ObstacleClass::Vegetation => {
                let (eff, phenology_lim) =
                    resolve_obstacle_transmission(o, resolved_sun.timestamp_ms);
                if eff >= 1.0 {
                    continue;
                }
                if let Some(lim) = phenology_lim {
                    record_limitation(lim);
                }
                eff
            }
        };
        for prism in &o.prisms {
            shadows.push(ObstacleShadow {
                obstacle_id: o.id.clone(),
                obstacle_class: o.obstacle_class,
                transmission,
                shadow: project_prism_shadow(prism, dir, resolved_plane_height),
            });
        }
    }

    if prepared.has_terrain {
        let origin_note = if plane_height.is_none() {
            " (ground elevation at the scene origin)"
        } else {
            ""
        };
        record_limitation(Failure::limitation(format!(
            "shadows are projected onto one flat plane at {resolved_plane_height:.2} m{origin_note}; on sloped terrain the shadow lands at the wrong height away from the origin"
        )));
    }

    let limitations = limitation_map.into_values().collect();
    Ok(SceneShadows {
        sun: resolved_sun.sun,
        plane_height: resolved_plane_height,
        shadows,
        limitations,
    })
}

/// Convenience wrapper accepting [`ProjectedShadowsOptions`].
pub fn projected_shadows_with_options(
    scene: &Scene,
    when: When,
    options: ProjectedShadowsOptions<'_>,
) -> OpenSunResult<SceneShadows> {
    projected_shadows(
        scene,
        when,
        options.plane_height,
        options.terrain,
        options.at,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{LEAF_OFF_TRANSMISSION, days_from_civil};
    use opensun_data_model::{
        BuildingObstacle, Footprint, Geometry, HeightQuality, PhenologyWindow, Position, Source,
        Transmission, VegetationObstacle,
    };
    use opensun_geometry::{LonLatDeg, ShadowSkipReason, Vec2, enu_to_lon_lat, point_in_projected_shadow};
    use opensun_terrain::{DemTile, ElevationGrid, lon_lat_to_tile, tile_key};
    use std::f64::consts::{FRAC_PI_4, PI};

    const ORIGIN: SceneOrigin = SceneOrigin { lon: 0.0, lat: 0.0 };

    fn at(e: f64, n: f64) -> LonLatDeg {
        enu_to_lon_lat(
            LonLatDeg {
                lon: ORIGIN.lon,
                lat: ORIGIN.lat,
            },
            Vec2 { e, n },
        )
    }

    fn flat_grid(elevation_metres: f32) -> ElevationGrid {
        const Z: u32 = 14;
        const SIZE: u32 = 8;
        let home = lon_lat_to_tile(ORIGIN.lon, ORIGIN.lat, Z);
        let mut tiles = BTreeMap::new();
        for tx in (home.x - 1)..=(home.x + 1) {
            for ty in (home.y - 1)..=(home.y + 1) {
                tiles.insert(
                    tile_key(tx, ty),
                    DemTile {
                        width: SIZE,
                        height: SIZE,
                        heights: vec![elevation_metres; (SIZE * SIZE) as usize],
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

    fn sun_45_south() -> When {
        When::Angles(SunAngles {
            altitude_rad: FRAC_PI_4,
            azimuth_rad: PI,
        })
    }

    #[test]
    fn analytic_10m_cube_shadow_at_45_and_26_565_deg() {
        let cube = cube_scene();
        let r = projected_shadows(&cube, sun_45_south(), None, None, None).expect("ok");
        assert_eq!(r.shadows.len(), 1);
        let s = &r.shadows[0];
        assert_eq!(s.obstacle_id, "cube");
        assert_eq!(s.obstacle_class, ObstacleClass::Building);
        assert!(matches!(s.shadow, PrismShadow::Shadow { .. }));

        assert!(point_in_projected_shadow(&s.shadow, Vec2 { e: 0.0, n: 14.0 }));
        assert!(!point_in_projected_shadow(&s.shadow, Vec2 { e: 0.0, n: 16.0 }));
        assert!(point_in_projected_shadow(&s.shadow, Vec2 { e: 0.0, n: 0.0 }));
        assert!(!point_in_projected_shadow(&s.shadow, Vec2 { e: 6.0, n: 10.0 }));

        // Bisect shadow tip to 15 m north.
        let mut inside = 14.0;
        let mut outside = 16.0;
        for _ in 0..60 {
            let mid = 0.5 * (inside + outside);
            if point_in_projected_shadow(&s.shadow, Vec2 { e: 0.0, n: mid }) {
                inside = mid;
            } else {
                outside = mid;
            }
        }
        assert!((0.5 * (inside + outside) - 15.0).abs() < 1e-6);

        // Doubles shadow length at atan(0.5): north wall at 5 m + 20 m shadow = 25 m.
        let r2 = projected_shadows(
            &cube,
            When::Angles(SunAngles {
                altitude_rad: 0.5_f64.atan(),
                azimuth_rad: PI,
            }),
            None,
            None,
            None,
        )
        .expect("ok");
        assert!(point_in_projected_shadow(
            &r2.shadows[0].shadow,
            Vec2 { e: 0.0, n: 24.9 }
        ));
        assert!(!point_in_projected_shadow(
            &r2.shadows[0].shadow,
            Vec2 { e: 0.0, n: 25.1 }
        ));

        // Sun below horizon emits None { SunAtOrBelowMinAltitude }.
        let night = projected_shadows(
            &cube,
            When::Angles(SunAngles {
                altitude_rad: -0.1,
                azimuth_rad: PI,
            }),
            None,
            None,
            None,
        )
        .expect("ok");
        assert_eq!(
            night.shadows[0].shadow,
            PrismShadow::None {
                reason: ShadowSkipReason::SunAtOrBelowMinAltitude
            }
        );
    }

    #[test]
    fn vegetation_transmission_multipolygon_and_dem_datum() {
        let mut scene = cube_scene();
        scene.vegetation.push(VegetationObstacle {
            id: "tree".to_string(),
            geometry: Geometry::Polygon(vec![rect(20.0, 30.0, 20.0, 30.0)]),
            base_height: 2.0,
            top_height: 8.0,
            transmission: Transmission { direct: 0.2 },
            phenology: None,
            source: Source {
                provider: "test".to_string(),
                source_id: "tree".to_string(),
            },
            kind: None,
            crown_diameter_metres: None,
            leaf_type: None,
            quality: None,
        });
        let a = projected_shadows(&scene, sun_45_south(), None, None, None).expect("ok");
        let b = projected_shadows(&scene.clone(), sun_45_south(), None, None, None).expect("ok");
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
        assert_eq!(
            a.shadows
                .iter()
                .map(|s| s.obstacle_id.as_str())
                .collect::<Vec<_>>(),
            vec!["cube", "tree"]
        );
        assert!((a.shadows[1].transmission - 0.2).abs() < 1e-12);

        // MultiPolygon emits one shadow per polygon, sharing obstacle_id.
        let mut mp_scene = cube_scene();
        mp_scene.buildings[0].footprint = Footprint::MultiPolygon(vec![
            vec![rect(-5.0, 5.0, -5.0, 5.0)],
            vec![rect(20.0, 30.0, -5.0, 5.0)],
        ]);
        let mp = projected_shadows(&mp_scene, sun_45_south(), None, None, None).expect("ok");
        assert_eq!(
            mp.shadows
                .iter()
                .map(|s| s.obstacle_id.as_str())
                .collect::<Vec<_>>(),
            vec!["cube", "cube"]
        );

        // DEM datum regression (Defect 2 + Defect C7): 519 m DEM matches 0 m geometry when defaulted.
        let cube = cube_scene();
        let terrain = TerrainInput::new(flat_grid(519.0));
        let flat = projected_shadows(&cube, sun_45_south(), None, None, None).expect("ok");
        let on_dem =
            projected_shadows(&cube, sun_45_south(), None, Some(&terrain), None).expect("ok");
        assert!((flat.plane_height - 0.0).abs() < 1e-9);
        assert!((on_dem.plane_height - 519.0).abs() < 1e-9);
        assert_eq!(on_dem.shadows, flat.shadows);

        let defaulted_lim = on_dem
            .limitations
            .iter()
            .find(|f| f.detail().contains("flat plane"))
            .expect("flat plane limitation");
        assert!(
            defaulted_lim
                .detail()
                .contains("519.00 m (ground elevation at the scene origin)")
        );

        // Explicit plane_height = 0 overrides DEM default and omits origin note.
        let explicit = projected_shadows_with_options(
            &cube,
            sun_45_south(),
            ProjectedShadowsOptions {
                plane_height: Some(0.0),
                terrain: Some(&terrain),
                at: None,
            },
        )
        .expect("ok");
        assert_eq!(explicit.plane_height, 0.0);
        assert!(point_in_projected_shadow(
            &explicit.shadows[0].shadow,
            Vec2 { e: 0.0, n: 524.0 }
        ));
        assert!(!point_in_projected_shadow(
            &explicit.shadows[0].shadow,
            Vec2 { e: 0.0, n: 15.0 }
        ));
        let explicit_lim = explicit
            .limitations
            .iter()
            .find(|f| f.detail().contains("flat plane"))
            .expect("flat plane limitation");
        assert!(
            !explicit_lim
                .detail()
                .contains("ground elevation at the scene origin")
        );
    }

    #[test]
    fn phase3_projected_shadows_apply_phenology_and_deduplicate_limitations() {
        let scene = Scene {
            origin: ORIGIN,
            buildings: vec![],
            vegetation: vec![VegetationObstacle {
                id: "grove".to_string(),
                geometry: Geometry::MultiPolygon(vec![
                    vec![rect(-5.0, 5.0, -5.0, 5.0)],
                    vec![rect(10.0, 20.0, -5.0, 5.0)],
                ]),
                base_height: 2.0,
                top_height: 10.0,
                transmission: Transmission { direct: 0.2 },
                phenology: Some(PhenologyWindow {
                    leaf_on_start: 100,
                    leaf_on_end: 280,
                }),
                source: Source {
                    provider: "test".to_string(),
                    source_id: "grove".to_string(),
                },
                kind: None,
                crown_diameter_metres: None,
                leaf_type: None,
                quality: None,
            }],
            terrain: None,
        };

        let winter_noon = (days_from_civil(2024, 1, 15) as f64) * 86_400_000.0 + 43_200_000.0;
        let winter =
            projected_shadows(&scene, When::Timestamp(winter_noon), None, None, None).expect("ok");
        assert_eq!(winter.shadows.len(), 2);
        assert!((winter.shadows[0].transmission - LEAF_OFF_TRANSMISSION).abs() < 1e-12);
        assert!((winter.shadows[1].transmission - LEAF_OFF_TRANSMISSION).abs() < 1e-12);
        let grove_lims: Vec<_> = winter
            .limitations
            .iter()
            .filter(|f| f.detail().starts_with("vegetation grove:"))
            .collect();
        assert_eq!(grove_lims.len(), 1);
    }
}