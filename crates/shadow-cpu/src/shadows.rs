//! Instantaneous planar and terrain-draped shadow projection in the scene ENU frame.

use crate::scene::{
    ObstacleClass, PreparedObstacle, PreparedScene, TerrainInput, ground_elevation, prepare_scene,
    resolve_obstacle_transmission,
};
use crate::visibility::{SunAngles, When, resolve_sun_at_coords, sun_direction_enu};
use opensun_data_model::{Failure, OpenSunResult, Scene, SceneOrigin};
use opensun_geometry::{
    EPS_LENGTH, EPS_SIN, LonLatDeg, PolygonWithHoles, Prism, PrismShadow, RoofMesh,
    ShadowSkipReason, Triangle3, Vec2, Vec3, enu_to_lon_lat, project_prism_shadow,
    project_roof_mesh_shadow, signed_area,
};
use opensun_terrain::sample_elevation;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAX_SUBDIV_EDGE_M: f64 = 25.0;
const DRAPE_MARCH_STEP_M: f64 = 15.0;
const DRAPE_MARCH_MAX_M: f64 = 5_000.0;
const DRAPE_BISECT_STEPS: usize = 24;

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
    pub drape_on_terrain: bool,
}

fn planar_fallback(p: Vec3, dir: Vec3, plane_height: f64) -> Vec2 {
    let h = p.u.max(plane_height);
    let k = (h - plane_height) / dir.u;
    Vec2 {
        e: p.e - dir.e * k,
        n: p.n - dir.n * k,
    }
}

fn drape_vertex_onto_terrain(
    p: Vec3,
    dir: Vec3,
    terrain: &TerrainInput,
    scene_origin: LonLatDeg,
    plane_height: f64,
    outside_dem: &mut bool,
) -> (Vec2, bool) {
    let ll0 = enu_to_lon_lat(scene_origin, Vec2 { e: p.e, n: p.n });
    let elev0 = match sample_elevation(&terrain.grid, ll0.lon, ll0.lat) {
        Ok(e0) => e0,
        Err(_) => {
            *outside_dem = true;
            return (
                planar_fallback(p, dir, plane_height),
                p.u > plane_height + EPS_LENGTH,
            );
        }
    };
    if p.u <= elev0 {
        return (Vec2 { e: p.e, n: p.n }, false);
    }
    let above_at_0 = p.u > elev0 + EPS_LENGTH;

    let mut tau_lo = 0.0_f64;
    let mut step_idx: usize = 1;
    loop {
        let tau = ((step_idx as f64) * DRAPE_MARCH_STEP_M).min(DRAPE_MARCH_MAX_M);
        let q = Vec3 {
            e: p.e - tau * dir.e,
            n: p.n - tau * dir.n,
            u: p.u - tau * dir.u,
        };
        let ll = enu_to_lon_lat(scene_origin, Vec2 { e: q.e, n: q.n });
        let elev = match sample_elevation(&terrain.grid, ll.lon, ll.lat) {
            Ok(ev) => ev,
            Err(_) => {
                *outside_dem = true;
                return (planar_fallback(p, dir, plane_height), above_at_0);
            }
        };
        if q.u <= elev {
            let mut lo = tau_lo;
            let mut hi = tau;
            for _ in 0..DRAPE_BISECT_STEPS {
                let mid = 0.5 * (lo + hi);
                let qm = Vec3 {
                    e: p.e - mid * dir.e,
                    n: p.n - mid * dir.n,
                    u: p.u - mid * dir.u,
                };
                let llm = enu_to_lon_lat(scene_origin, Vec2 { e: qm.e, n: qm.n });
                match sample_elevation(&terrain.grid, llm.lon, llm.lat) {
                    Ok(em) => {
                        if qm.u <= em {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    Err(_) => {
                        *outside_dem = true;
                        return (planar_fallback(p, dir, plane_height), above_at_0);
                    }
                }
            }
            let tau_hit = 0.5 * (lo + hi);
            return (
                Vec2 {
                    e: p.e - tau_hit * dir.e,
                    n: p.n - tau_hit * dir.n,
                },
                above_at_0,
            );
        }

        tau_lo = tau;
        if tau >= DRAPE_MARCH_MAX_M {
            let tau_ext = DRAPE_MARCH_MAX_M + (q.u - elev) / dir.u;
            return (
                Vec2 {
                    e: p.e - tau_ext * dir.e,
                    n: p.n - tau_ext * dir.n,
                },
                above_at_0,
            );
        }
        step_idx += 1;
    }
}

fn subdivide_ring_2d(ring: &[Vec2], max_len: f64) -> Vec<Vec2> {
    if ring.len() < 2 {
        return ring.to_vec();
    }
    let mut out = Vec::with_capacity(ring.len());
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        let dist = ((b.e - a.e).powi(2) + (b.n - a.n).powi(2)).sqrt();
        let n_segs = if dist > max_len {
            (dist / max_len).ceil() as usize
        } else {
            1
        };
        for k in 0..n_segs {
            let s = (k as f64) / (n_segs as f64);
            out.push(Vec2 {
                e: a.e + s * (b.e - a.e),
                n: a.n + s * (b.n - a.n),
            });
        }
    }
    out
}

fn dist2_3d(a: Vec3, b: Vec3) -> f64 {
    (b.e - a.e).powi(2) + (b.n - a.n).powi(2) + (b.u - a.u).powi(2)
}

fn midpoint_3d(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        e: 0.5 * (a.e + b.e),
        n: 0.5 * (a.n + b.n),
        u: 0.5 * (a.u + b.u),
    }
}

fn subdivide_triangle_3d(tri: Triangle3, max_len_sq: f64, out: &mut Vec<Triangle3>) {
    let dab = dist2_3d(tri.a, tri.b);
    let dbc = dist2_3d(tri.b, tri.c);
    let dca = dist2_3d(tri.c, tri.a);
    if dab.max(dbc).max(dca) <= max_len_sq {
        out.push(tri);
        return;
    }
    if dab >= dbc && dab >= dca {
        let m = midpoint_3d(tri.a, tri.b);
        subdivide_triangle_3d(
            Triangle3 {
                a: tri.a,
                b: m,
                c: tri.c,
            },
            max_len_sq,
            out,
        );
        subdivide_triangle_3d(
            Triangle3 {
                a: m,
                b: tri.b,
                c: tri.c,
            },
            max_len_sq,
            out,
        );
    } else if dbc >= dca {
        let m = midpoint_3d(tri.b, tri.c);
        subdivide_triangle_3d(
            Triangle3 {
                a: tri.a,
                b: tri.b,
                c: m,
            },
            max_len_sq,
            out,
        );
        subdivide_triangle_3d(
            Triangle3 {
                a: tri.a,
                b: m,
                c: tri.c,
            },
            max_len_sq,
            out,
        );
    } else {
        let m = midpoint_3d(tri.c, tri.a);
        subdivide_triangle_3d(
            Triangle3 {
                a: tri.a,
                b: tri.b,
                c: m,
            },
            max_len_sq,
            out,
        );
        subdivide_triangle_3d(
            Triangle3 {
                a: m,
                b: tri.b,
                c: tri.c,
            },
            max_len_sq,
            out,
        );
    }
}

fn drape_prism_onto_terrain(
    prism: &Prism,
    dir: Vec3,
    terrain: &TerrainInput,
    scene_origin: LonLatDeg,
    plane_height: f64,
    outside_dem: &mut bool,
) -> Vec<PolygonWithHoles> {
    if prism.roof_height <= prism.base_height + EPS_LENGTH {
        return Vec::new();
    }
    let outer_sub = subdivide_ring_2d(&prism.footprint.outer, MAX_SUBDIV_EDGE_M);
    let holes_sub: Vec<Vec<Vec2>> = prism
        .footprint
        .holes
        .iter()
        .map(|h| subdivide_ring_2d(h, MAX_SUBDIV_EDGE_M))
        .collect();

    let mut drape_ring = |ring: &[Vec2], u: f64| -> (Vec<Vec2>, bool) {
        let mut any_above = false;
        let pts = ring
            .iter()
            .map(|v| {
                let (pt, above) = drape_vertex_onto_terrain(
                    Vec3 { e: v.e, n: v.n, u },
                    dir,
                    terrain,
                    scene_origin,
                    plane_height,
                    outside_dem,
                );
                if above {
                    any_above = true;
                }
                pt
            })
            .collect();
        (pts, any_above)
    };

    let (roof_outer, mut any_roof_above) = drape_ring(&outer_sub, prism.roof_height);
    let mut roof_holes = Vec::with_capacity(holes_sub.len());
    for h in &holes_sub {
        let (rh, above) = drape_ring(h, prism.roof_height);
        if above {
            any_roof_above = true;
        }
        roof_holes.push(rh);
    }
    if !any_roof_above {
        return Vec::new();
    }

    let (base_outer, _) = drape_ring(&outer_sub, prism.base_height);
    let mut base_holes = Vec::with_capacity(holes_sub.len());
    for h in &holes_sub {
        base_holes.push(drape_ring(h, prism.base_height).0);
    }

    let min_area = EPS_LENGTH * EPS_LENGTH;
    let mut pieces = Vec::new();
    if signed_area(&base_outer).abs() > min_area {
        pieces.push(PolygonWithHoles {
            outer: base_outer.clone(),
            holes: base_holes.clone(),
        });
    }
    if signed_area(&roof_outer).abs() > min_area {
        pieces.push(PolygonWithHoles {
            outer: roof_outer.clone(),
            holes: roof_holes.clone(),
        });
    }

    let mut sweep = |base_r: &[Vec2], roof_r: &[Vec2]| {
        if base_r.is_empty() {
            return;
        }
        let mut j = base_r.len() - 1;
        for i in 0..base_r.len() {
            let quad = vec![base_r[j], base_r[i], roof_r[i], roof_r[j]];
            if signed_area(&quad).abs() > min_area {
                pieces.push(PolygonWithHoles {
                    outer: quad,
                    holes: Vec::new(),
                });
            }
            j = i;
        }
    };
    sweep(&base_outer, &roof_outer);
    for (bh, rh) in base_holes.iter().zip(roof_holes.iter()) {
        sweep(bh, rh);
    }

    pieces
}

fn drape_roof_mesh_onto_terrain(
    roof: &RoofMesh,
    eaves_height: f64,
    dir: Vec3,
    terrain: &TerrainInput,
    scene_origin: LonLatDeg,
    plane_height: f64,
    outside_dem: &mut bool,
) -> Vec<PolygonWithHoles> {
    let max_len_sq = MAX_SUBDIV_EDGE_M * MAX_SUBDIV_EDGE_M;
    let min_area = EPS_LENGTH * EPS_LENGTH;
    let mut pieces = Vec::new();
    let mut sub_tris = Vec::new();

    for &tri in &roof.triangles {
        sub_tris.clear();
        subdivide_triangle_3d(tri, max_len_sq, &mut sub_tris);
        for st in &sub_tris {
            let (pa, aa) = drape_vertex_onto_terrain(
                st.a,
                dir,
                terrain,
                scene_origin,
                plane_height,
                outside_dem,
            );
            let (pb, ab) = drape_vertex_onto_terrain(
                st.b,
                dir,
                terrain,
                scene_origin,
                plane_height,
                outside_dem,
            );
            let (pc, ac) = drape_vertex_onto_terrain(
                st.c,
                dir,
                terrain,
                scene_origin,
                plane_height,
                outside_dem,
            );
            if !(aa || ab || ac) {
                continue;
            }
            let outer = vec![pa, pb, pc];
            if signed_area(&outer).abs() > min_area {
                pieces.push(PolygonWithHoles {
                    outer,
                    holes: Vec::new(),
                });
            }
        }
    }

    for &(a, b) in &roof.edges_3d {
        if a.u.max(b.u) <= eaves_height + EPS_LENGTH {
            continue;
        }
        let len3 = dist2_3d(a, b).sqrt();
        let n_segs = if len3 > MAX_SUBDIV_EDGE_M {
            ((len3 / MAX_SUBDIV_EDGE_M).ceil() as usize).next_power_of_two()
        } else {
            1
        };
        for k in 0..n_segs {
            let s0 = (k as f64) / (n_segs as f64);
            let s1 = ((k + 1) as f64) / (n_segs as f64);
            let p0 = Vec3 {
                e: a.e + s0 * (b.e - a.e),
                n: a.n + s0 * (b.n - a.n),
                u: a.u + s0 * (b.u - a.u),
            };
            let p1 = Vec3 {
                e: a.e + s1 * (b.e - a.e),
                n: a.n + s1 * (b.n - a.n),
                u: a.u + s1 * (b.u - a.u),
            };
            if p0.u.max(p1.u) <= eaves_height + EPS_LENGTH {
                continue;
            }
            let p0_base = Vec3 {
                e: p0.e,
                n: p0.n,
                u: eaves_height,
            };
            let p1_base = Vec3 {
                e: p1.e,
                n: p1.n,
                u: eaves_height,
            };
            let p0_top = Vec3 {
                u: p0.u.max(eaves_height),
                ..p0
            };
            let p1_top = Vec3 {
                u: p1.u.max(eaves_height),
                ..p1
            };
            let (q0b, _) = drape_vertex_onto_terrain(
                p0_base,
                dir,
                terrain,
                scene_origin,
                plane_height,
                outside_dem,
            );
            let (q1b, _) = drape_vertex_onto_terrain(
                p1_base,
                dir,
                terrain,
                scene_origin,
                plane_height,
                outside_dem,
            );
            let (q1t, a1) = drape_vertex_onto_terrain(
                p1_top,
                dir,
                terrain,
                scene_origin,
                plane_height,
                outside_dem,
            );
            let (q0t, a0) = drape_vertex_onto_terrain(
                p0_top,
                dir,
                terrain,
                scene_origin,
                plane_height,
                outside_dem,
            );
            if !(a0 || a1) {
                continue;
            }
            let outer = vec![q0b, q1b, q1t, q0t];
            if signed_area(&outer).abs() > min_area {
                pieces.push(PolygonWithHoles {
                    outer,
                    holes: Vec::new(),
                });
            }
        }
    }

    pieces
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
    projected_shadows_with_options(
        scene,
        when,
        ProjectedShadowsOptions {
            plane_height,
            terrain,
            at,
            drape_on_terrain: false,
        },
    )
}

/// Project every obstacle in `scene` using [`ProjectedShadowsOptions`] (planar or terrain-draped).
pub fn projected_shadows_with_options(
    scene: &Scene,
    when: When,
    options: ProjectedShadowsOptions<'_>,
) -> OpenSunResult<SceneShadows> {
    if let Some(ph) = options.plane_height
        && !ph.is_finite()
    {
        return Err(Failure::malformed(format!(
            "plane_height must be finite metres, got {ph}"
        )));
    }
    let prepared = prepare_scene(scene, options.terrain)?;
    projected_shadows_from_prepared(scene.origin, &prepared, when, options)
}

/// Project an already-prepared [`PreparedScene`] anchored at `scene_origin`, avoiding repeated
/// WGS84-to-ENU footprint conversion and 3D LoD2 roof triangulation across interactive time steps.
pub fn projected_shadows_from_prepared(
    scene_origin: SceneOrigin,
    prepared: &PreparedScene,
    when: When,
    options: ProjectedShadowsOptions<'_>,
) -> OpenSunResult<SceneShadows> {
    let plane_height = options.plane_height;
    let terrain = options.terrain;
    let at = options.at;

    if let Some(ph) = plane_height
        && !ph.is_finite()
    {
        return Err(Failure::malformed(format!(
            "plane_height must be finite metres, got {ph}"
        )));
    }

    let origin_ground = ground_elevation(terrain, scene_origin.lon, scene_origin.lat)?;
    let resolved_plane_height = plane_height.unwrap_or(origin_ground);
    let where_origin = at.unwrap_or(scene_origin);
    let resolved_sun = resolve_sun_at_coords(where_origin.lon, where_origin.lat, when)?;
    let dir = sun_direction_enu(resolved_sun.sun);
    let scene_origin_ll = LonLatDeg {
        lon: scene_origin.lon,
        lat: scene_origin.lat,
    };

    let mut limitation_map: BTreeMap<(&'static str, String), Failure> = BTreeMap::new();
    let mut record_limitation = |f: Failure| {
        limitation_map.insert((f.kind_str(), f.detail().to_string()), f);
    };
    for lim in &prepared.limitations {
        record_limitation(lim.clone());
    }

    let mut obstacles: Vec<&PreparedObstacle> = prepared
        .buildings
        .iter()
        .chain(prepared.vegetation.iter())
        .collect();
    obstacles.sort_by(|a, b| a.id.cmp(&b.id));

    let drape_terrain = if options.drape_on_terrain {
        terrain
    } else {
        None
    };
    let mut any_outside_dem = false;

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

        if let Some(t) = drape_terrain {
            for (idx, prism) in o.prisms.iter().enumerate() {
                let shadow = if dir.u <= EPS_SIN {
                    PrismShadow::None {
                        reason: ShadowSkipReason::SunAtOrBelowMinAltitude,
                    }
                } else {
                    let mut pieces = drape_prism_onto_terrain(
                        prism,
                        dir,
                        t,
                        scene_origin_ll,
                        resolved_plane_height,
                        &mut any_outside_dem,
                    );
                    if idx == 0
                        && let Some((mesh, eaves_u)) = &o.roof_mesh
                    {
                        pieces.extend(drape_roof_mesh_onto_terrain(
                            mesh,
                            *eaves_u,
                            dir,
                            t,
                            scene_origin_ll,
                            resolved_plane_height,
                            &mut any_outside_dem,
                        ));
                    }
                    if pieces.is_empty() {
                        PrismShadow::None {
                            reason: ShadowSkipReason::PrismAtOrBelowPlane,
                        }
                    } else {
                        PrismShadow::Shadow { pieces }
                    }
                };
                shadows.push(ObstacleShadow {
                    obstacle_id: o.id.clone(),
                    obstacle_class: o.obstacle_class,
                    transmission,
                    shadow,
                });
            }
        } else {
            for (idx, prism) in o.prisms.iter().enumerate() {
                let mut shadow = project_prism_shadow(prism, dir, resolved_plane_height);
                if idx == 0
                    && let Some((mesh, eaves_u)) = &o.roof_mesh
                {
                    let roof_pieces =
                        project_roof_mesh_shadow(mesh, *eaves_u, dir, resolved_plane_height);
                    if !roof_pieces.is_empty() {
                        match &mut shadow {
                            PrismShadow::Shadow { pieces } => pieces.extend(roof_pieces),
                            PrismShadow::None {
                                reason: ShadowSkipReason::PrismAtOrBelowPlane,
                            } => {
                                shadow = PrismShadow::Shadow {
                                    pieces: roof_pieces,
                                };
                            }
                            PrismShadow::None {
                                reason: ShadowSkipReason::SunAtOrBelowMinAltitude,
                            } => {}
                        }
                    }
                }
                shadows.push(ObstacleShadow {
                    obstacle_id: o.id.clone(),
                    obstacle_class: o.obstacle_class,
                    transmission,
                    shadow,
                });
            }
        }
    }

    if any_outside_dem {
        record_limitation(Failure::limitation(
            "one or more shadow vertices extended beyond DEM coverage and were projected onto the origin datum plane",
        ));
    } else if prepared.has_terrain && !options.drape_on_terrain {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{LEAF_OFF_TRANSMISSION, days_from_civil};
    use opensun_data_model::{
        BuildingObstacle, Footprint, Geometry, HeightQuality, PhenologyWindow, Position, Source,
        Transmission, VegetationObstacle,
    };
    use opensun_geometry::{
        LonLatDeg, ShadowSkipReason, Vec2, enu_to_lon_lat, point_in_projected_shadow,
    };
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

        assert!(point_in_projected_shadow(
            &s.shadow,
            Vec2 { e: 0.0, n: 14.0 }
        ));
        assert!(!point_in_projected_shadow(
            &s.shadow,
            Vec2 { e: 0.0, n: 16.0 }
        ));
        assert!(point_in_projected_shadow(
            &s.shadow,
            Vec2 { e: 0.0, n: 0.0 }
        ));
        assert!(!point_in_projected_shadow(
            &s.shadow,
            Vec2 { e: 6.0, n: 10.0 }
        ));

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

        // DEM datum check: 519 m flat DEM matches 0 m geometry when planeHeight defaults to ground elevation.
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
                drape_on_terrain: false,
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

    #[test]
    fn lod2_gabled_roof_planar_shadow_exceeds_flat_eaves_and_slices_above_eaves() {
        use opensun_data_model::{
            DataQualityLevel, DataSourceRef, RoofResult, RoofShape, data_quality,
        };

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

        let mut flat_eaves = cube_scene();
        flat_eaves.buildings[0].roof_height = 3.0;

        let mut gabled = flat_eaves.clone();
        gabled.buildings[0].roof = Some(RoofResult {
            shape: RoofShape::Gabled,
            ridge_height: Some(9.0),
            quality: data_quality(
                DataQualityLevel::Authoritative,
                DataSourceRef::new("cityjson", Some("g1".to_string())),
                vec![],
                vec![],
            ),
            faces_3d: vec![vec![south_slope], vec![north_slope]],
        });

        // 1. At 45 deg due-South sun, flat 3 m eaves stops at n = 8.0 m, while 9 m ridge reaches n = 9.0 m.
        let s_flat = projected_shadows(&flat_eaves, sun_45_south(), None, None, None).unwrap();
        let s_gabled = projected_shadows(&gabled, sun_45_south(), None, None, None).unwrap();
        assert!(!point_in_projected_shadow(
            &s_flat.shadows[0].shadow,
            Vec2 { e: 0.0, n: 8.6 }
        ));
        assert!(point_in_projected_shadow(
            &s_gabled.shadows[0].shadow,
            Vec2 { e: 0.0, n: 8.6 }
        ));
        assert!(!point_in_projected_shadow(
            &s_gabled.shadows[0].shadow,
            Vec2 { e: 0.0, n: 9.4 }
        ));

        // 2. Plane at u = 3.5 m (above 3.0 m eaves, below 9.0 m ridge):
        //    flat prism returns PrismAtOrBelowPlane, while gabled roof still emits Shadow { pieces } reaching n = 0 + (9 - 3.5) = 5.5 m!
        let flat_p35 =
            projected_shadows(&flat_eaves, sun_45_south(), Some(3.5), None, None).unwrap();
        assert_eq!(
            flat_p35.shadows[0].shadow,
            PrismShadow::None {
                reason: ShadowSkipReason::PrismAtOrBelowPlane
            }
        );
        let gabled_p35 = projected_shadows(&gabled, sun_45_south(), Some(3.5), None, None).unwrap();
        assert!(point_in_projected_shadow(
            &gabled_p35.shadows[0].shadow,
            Vec2 { e: 0.0, n: 5.3 }
        ));
        assert!(!point_in_projected_shadow(
            &gabled_p35.shadows[0].shadow,
            Vec2 { e: 0.0, n: 5.7 }
        ));
    }

    fn sloped_grid(slope_m_per_north_m: f64, radius_tiles: i64) -> ElevationGrid {
        use opensun_geometry::lon_lat_to_enu;
        use opensun_terrain::{Tile, tile_pixel_to_lon_lat};

        const Z: u32 = 16;
        const SIZE: u32 = 64;
        let origin_ll = LonLatDeg {
            lon: ORIGIN.lon,
            lat: ORIGIN.lat,
        };
        let home = lon_lat_to_tile(ORIGIN.lon, ORIGIN.lat, Z);
        let mut tiles = BTreeMap::new();
        for dx in -radius_tiles..=radius_tiles {
            for dy in -radius_tiles..=radius_tiles {
                let tx = home.x + dx;
                let ty = home.y + dy;
                let mut heights = vec![0.0_f32; (SIZE * SIZE) as usize];
                for py in 0..SIZE {
                    for px in 0..SIZE {
                        let ll = tile_pixel_to_lon_lat(Tile { z: Z, x: tx, y: ty }, px, py, SIZE);
                        let n = lon_lat_to_enu(origin_ll, ll).n;
                        heights[(py * SIZE + px) as usize] = (slope_m_per_north_m * n) as f32;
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

    #[test]
    fn terrain_draped_shadow_upslope_downslope_duality_subdivision_and_dem_edge_fallback() {
        use crate::scene::Observer;
        use crate::visibility::{Occlusion, point_sun_visibility};

        // Building with north wall at n = 0.0 and anchor at (-5.0, 0.0) so ground_anchor == z_dem(-5, 0) == 0.0 m,
        // roof_height H = 12.0 m. Also use an 80 m E-W span ([-40..40]) to exercise >25 m edge subdivision!
        let corners = [(40.0, 0.0), (-40.0, 0.0), (-40.0, -10.0), (40.0, -10.0)];
        let mut ring: Vec<Position> = corners
            .into_iter()
            .map(|(e, n)| {
                let p = at(e, n);
                vec![p.lon, p.lat]
            })
            .collect();
        ring.push(ring[0].clone());

        let h = 12.0;
        let scene = Scene {
            origin: ORIGIN,
            buildings: vec![BuildingObstacle {
                id: "wide-block".to_string(),
                footprint: Footprint::Polygon(vec![ring]),
                base_height: 0.0,
                roof_height: h,
                height_quality: HeightQuality::Surveyed,
                source: Source {
                    provider: "test".to_string(),
                    source_id: "wb".to_string(),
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

        let m = 0.20; // 20% grade

        // 1. Upslope northward (`z_dem = +0.2 * n`): sun 45° due South -> shadow shortened to H / (1 + m) = 12 / 1.2 = 10.0 m!
        //    (Flat plane would wrongly project to 12.0 m.)
        let up_terrain = TerrainInput::new(sloped_grid(m, 1));
        let up_draped = projected_shadows_with_options(
            &scene,
            sun_45_south(),
            ProjectedShadowsOptions {
                plane_height: None,
                terrain: Some(&up_terrain),
                at: None,
                drape_on_terrain: true,
            },
        )
        .expect("upslope drape ok");

        // No flat-plane limitation when drape_on_terrain == true and inside DEM coverage!
        assert!(
            !up_draped
                .limitations
                .iter()
                .any(|f| f.detail().contains("flat plane"))
        );

        let expected_up = h / (1.0 + m); // 10.0 m
        for &(n_test, expect_shaded) in &[(9.7, true), (10.3, false), (11.5, false)] {
            let in_draped =
                point_in_projected_shadow(&up_draped.shadows[0].shadow, Vec2 { e: 0.0, n: n_test });
            assert_eq!(
                in_draped, expect_shaded,
                "upslope drape mismatch at n={n_test}"
            );

            let ll = at(0.0, n_test);
            let vis = point_sun_visibility(
                &scene,
                &Observer::ground(ll.lon, ll.lat, 0.0),
                sun_45_south(),
                Some(&up_terrain),
            )
            .expect("upslope vis ok");
            let blocked_by_bldg = matches!(vis.occlusion, Occlusion::Building { .. });
            assert_eq!(
                in_draped, blocked_by_bldg,
                "upslope shadow/visibility duality mismatch at n={n_test} (expected reach {expected_up})"
            );
        }

        // Verify 80 m edge was subdivided (> 4 outer vertices on roof polygon piece).
        if let PrismShadow::Shadow { pieces } = &up_draped.shadows[0].shadow {
            assert!(pieces.iter().any(|p| p.outer.len() > 4));
        } else {
            panic!("expected draped shadow pieces");
        }

        // 2. Downslope northward (`z_dem = -0.2 * n`): sun 45° due South -> shadow lengthened to H / (1 - m) = 12 / 0.8 = 15.0 m!
        //    (Flat plane would stop short at 12.0 m.)
        let down_terrain = TerrainInput::new(sloped_grid(-m, 1));
        let down_draped = projected_shadows_with_options(
            &scene,
            sun_45_south(),
            ProjectedShadowsOptions {
                plane_height: None,
                terrain: Some(&down_terrain),
                at: None,
                drape_on_terrain: true,
            },
        )
        .expect("downslope drape ok");

        let expected_down = h / (1.0 - m); // 15.0 m
        for &(n_test, expect_shaded) in &[(13.5, true), (14.7, true), (15.3, false)] {
            let in_draped = point_in_projected_shadow(
                &down_draped.shadows[0].shadow,
                Vec2 { e: 0.0, n: n_test },
            );
            assert_eq!(
                in_draped, expect_shaded,
                "downslope drape mismatch at n={n_test}"
            );

            let ll = at(0.0, n_test);
            let vis = point_sun_visibility(
                &scene,
                &Observer::ground(ll.lon, ll.lat, 0.0),
                sun_45_south(),
                Some(&down_terrain),
            )
            .expect("downslope vis ok");
            let blocked_by_bldg = matches!(vis.occlusion, Occlusion::Building { .. });
            assert_eq!(
                in_draped, blocked_by_bldg,
                "downslope shadow/visibility duality mismatch at n={n_test} (expected reach {expected_down})"
            );
        }

        // 3. Low grazing sun (~2.4 km reach > 3x3 zoom-16 tile extent) projects beyond DEM coverage and records fallback limitation.
        let bounded_terrain = TerrainInput::new(sloped_grid(0.0, 1));
        let low_sun = When::Angles(SunAngles {
            altitude_rad: 0.005,
            azimuth_rad: PI,
        });
        let edge_res = projected_shadows_with_options(
            &scene,
            low_sun,
            ProjectedShadowsOptions {
                plane_height: None,
                terrain: Some(&bounded_terrain),
                at: None,
                drape_on_terrain: true,
            },
        )
        .expect("dem edge fallback ok");
        assert!(edge_res.limitations.iter().any(|f| {
            f.detail()
                == "one or more shadow vertices extended beyond DEM coverage and were projected onto the origin datum plane"
        }));
    }
}
