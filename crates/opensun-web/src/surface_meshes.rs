//! 3D WebGL vertex packer and accessible GeoJSON label builder for surveyed LoD2 roofs
//! and 3D roof/facade solar-irradiance heatmaps.

use opensun_analysis::{LoadedScene, PreparedScene, SceneSurfaceSolarResult, SurfaceFacetKind};
use opensun_geometry::{LonLatDeg, Triangle3, Vec2, Vec3, enu_to_lon_lat, triangulate_ring_3d};
use serde_json::{Value, json};

/// 7 `f32` attributes per WebGL vertex: `[lon, lat, alt_m, r, g, b, a]`.
pub const SURFACE_3D_VERTEX_STRIDE_FLOATS: usize = 7;

fn tier_rgba(norm_01: f64) -> [f32; 4] {
    let t = norm_01.clamp(0.0, 1.0);
    if t < 0.20 {
        [0.173, 0.322, 0.510, 0.88] // #2c5282
    } else if t < 0.40 {
        [0.192, 0.510, 0.808, 0.88] // #3182ce
    } else if t < 0.60 {
        [0.220, 0.631, 0.412, 0.88] // #38a169
    } else if t < 0.80 {
        [0.839, 0.620, 0.180, 0.90] // #d69e2e
    } else {
        [0.867, 0.420, 0.125, 0.92] // #dd6b20
    }
}

#[inline]
fn push_vert(out: &mut Vec<f32>, lon: f64, lat: f64, alt_m: f64, rgba: [f32; 4]) {
    out.push(lon as f32);
    out.push(lat as f32);
    out.push(alt_m as f32);
    out.extend_from_slice(&rgba);
}

fn push_tri_enu(out: &mut Vec<f32>, origin_ll: LonLatDeg, tri: Triangle3, rgba: [f32; 4]) {
    for v in [tri.a, tri.b, tri.c] {
        let ll = enu_to_lon_lat(origin_ll, Vec2 { e: v.e, n: v.n });
        push_vert(out, ll.lon, ll.lat, v.u, rgba);
    }
}

/// Pack 3D triangles (`[lon, lat, alt_m, r, g, b, a]` per vertex) for MapLibre's custom WebGL layer.
///
/// - When `surface_solar` is `Some`, packs all evaluated 3D roof facets and vertical facade walls
///   colored by their `f64`-computed `global_irradiation_wh_per_m2` tier.
/// - Otherwise, packs any 3D LoD2 `roof_mesh` triangles and gable curtains from `prepared` with
///   directional normal shading so pitched roofs render in 3D above MapLibre's eaves walls.
pub fn pack_surface_3d_webgl_vertices(
    loaded: &LoadedScene,
    prepared: Option<&PreparedScene>,
    surface_solar: Option<&SceneSurfaceSolarResult>,
) -> Vec<f32> {
    let mut out = Vec::new();
    let origin_ll = LonLatDeg {
        lon: loaded.scene.origin.lon,
        lat: loaded.scene.origin.lat,
    };

    if let Some(solar) = surface_solar {
        let span = (solar.max_facet_gti_wh_per_m2 - solar.min_facet_gti_wh_per_m2).max(1.0);
        for b in &solar.buildings {
            for f in &b.facets {
                let norm = (f.global_irradiation_wh_per_m2 - solar.min_facet_gti_wh_per_m2) / span;
                let rgba = tier_rgba(norm);
                let ring = if f.polygon_3d.len() > 1 && f.polygon_3d.first() == f.polygon_3d.last()
                {
                    &f.polygon_3d[..f.polygon_3d.len() - 1]
                } else {
                    f.polygon_3d.as_slice()
                };
                if ring.len() == 3 {
                    for p in ring {
                        push_vert(&mut out, p[0], p[1], p[2], rgba);
                    }
                } else if ring.len() == 4 {
                    for idx in [0, 1, 2, 0, 2, 3] {
                        let p = ring[idx];
                        push_vert(&mut out, p[0], p[1], p[2], rgba);
                    }
                } else if ring.len() > 4 {
                    // Fan triangulation around polygon centroid for planar 2.5D roof polygons
                    let inv = 1.0 / (ring.len() as f64);
                    let c = [
                        ring.iter().map(|p| p[0]).sum::<f64>() * inv,
                        ring.iter().map(|p| p[1]).sum::<f64>() * inv,
                        ring.iter().map(|p| p[2]).sum::<f64>() * inv,
                    ];
                    for i in 0..ring.len() {
                        let a = ring[i];
                        let b_pt = ring[(i + 1) % ring.len()];
                        push_vert(&mut out, c[0], c[1], c[2], rgba);
                        push_vert(&mut out, a[0], a[1], a[2], rgba);
                        push_vert(&mut out, b_pt[0], b_pt[1], b_pt[2], rgba);
                    }
                }
            }
        }
        return out;
    }

    let Some(prep) = prepared else {
        return out;
    };
    for b in &prep.buildings {
        let Some((mesh, eaves_u)) = &b.roof_mesh else {
            continue;
        };
        for &tri in &mesh.triangles {
            let ab = Vec3 {
                e: tri.b.e - tri.a.e,
                n: tri.b.n - tri.a.n,
                u: tri.b.u - tri.a.u,
            };
            let ac = Vec3 {
                e: tri.c.e - tri.a.e,
                n: tri.c.n - tri.a.n,
                u: tri.c.u - tri.a.u,
            };
            let ne = ab.n * ac.u - ab.u * ac.n;
            let nn = ab.u * ac.e - ab.e * ac.u;
            let nu = ab.e * ac.n - ab.n * ac.e;
            let len = (ne * ne + nn * nn + nu * nu).sqrt().max(1e-9);
            // Warm directional terracotta/slate roof shading independent of solar truth
            let light = ((0.35 * ne - 0.55 * nn + 0.75 * nu.abs()) / len).clamp(-1.0, 1.0);
            let shade = (0.68 + 0.25 * light) as f32;
            let rgba = [0.22 * shade, 0.45 * shade, 0.72 * shade, 0.92];
            push_tri_enu(&mut out, origin_ll, tri, rgba);
        }
        for &(va, vb) in &mesh.edges_3d {
            if va.u.max(vb.u) <= *eaves_u + 1e-4 {
                continue;
            }
            let quad = [
                Vec3 {
                    e: va.e,
                    n: va.n,
                    u: *eaves_u,
                },
                Vec3 {
                    e: vb.e,
                    n: vb.n,
                    u: *eaves_u,
                },
                vb,
                va,
            ];
            for tri in triangulate_ring_3d(&quad) {
                push_tri_enu(&mut out, origin_ll, tri, [0.18, 0.36, 0.58, 0.90]);
            }
        }
    }
    out
}

/// Build accessible GeoJSON point labels for evaluated 3D roof and facade solar facets.
pub fn surface_solar_labels_to_geojson(solar: &SceneSurfaceSolarResult) -> Value {
    let mut features = Vec::new();
    for b in &solar.buildings {
        for f in &b.facets {
            let slice = if f.polygon_3d.len() > 1 && f.polygon_3d.first() == f.polygon_3d.last() {
                &f.polygon_3d[..f.polygon_3d.len() - 1]
            } else {
                f.polygon_3d.as_slice()
            };
            if slice.is_empty() {
                continue;
            }
            let inv = 1.0 / (slice.len() as f64);
            let lon = slice.iter().map(|p| p[0]).sum::<f64>() * inv;
            let lat = slice.iter().map(|p| p[1]).sum::<f64>() * inv;
            let prefix = match f.kind {
                SurfaceFacetKind::Roof => "Roof",
                SurfaceFacetKind::Facade => "Wall",
            };
            let kwh = f.global_irradiation_wh_per_m2 / 1000.0;
            features.push(json!({
                "type": "Feature",
                "geometry": { "type": "Point", "coordinates": [lon, lat] },
                "properties": {
                    "buildingId": f.building_id,
                    "kind": match f.kind {
                        SurfaceFacetKind::Roof => "roof",
                        SurfaceFacetKind::Facade => "facade",
                    },
                    "label": format!("{prefix} {kwh:.1}kWh")
                }
            }));
        }
    }
    json!({
        "type": "FeatureCollection",
        "features": features
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify_scenes::verify_scene;
    use opensun_analysis::{
        SandboxBuildingSpec, SurfaceSolarAnalysisRequest, ZeroClock, add_sandbox_building,
        analyze_surface_solar, prepare_scene,
    };
    use opensun_data_model::SceneOrigin;

    #[test]
    fn packs_3d_roof_mesh_and_surface_solar_heatmap_vertices_and_labels() {
        let origin = SceneOrigin {
            lon: 11.5756,
            lat: 48.1372,
        };
        let loaded = add_sandbox_building(
            None,
            &SandboxBuildingSpec {
                id: Some("gabled-1".to_string()),
                lon: origin.lon,
                lat: origin.lat,
                width_metres: 10.0,
                depth_metres: 8.0,
                azimuth_deg: 0.0,
                eaves_height_metres: 6.0,
                ridge_height_metres: Some(9.0),
            },
            origin,
        )
        .unwrap();
        let prep = prepare_scene(&loaded.scene, None).unwrap();
        let roof_verts = pack_surface_3d_webgl_vertices(&loaded, Some(&prep), None);
        assert!(!roof_verts.is_empty());
        assert_eq!(roof_verts.len() % SURFACE_3D_VERTEX_STRIDE_FLOATS, 0);

        let vs = verify_scene("buildings").unwrap();
        let surf = analyze_surface_solar(
            &SurfaceSolarAnalysisRequest {
                loaded: &vs.loaded,
                prepared: None,
                building_id: Some("b-surveyed"),
                timestamp: 1_782_043_200_000.0,
                interval_minutes: Some(60.0),
                linke_turbidity: None,
            },
            &ZeroClock,
        )
        .unwrap();
        let heat_verts =
            pack_surface_3d_webgl_vertices(&vs.loaded, None, Some(&surf.surface_solar));
        assert!(!heat_verts.is_empty());
        let fc = surface_solar_labels_to_geojson(&surf.surface_solar);
        assert!(!fc["features"].as_array().unwrap().is_empty());
    }
}
