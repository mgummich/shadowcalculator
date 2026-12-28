//! 3D LoD2 pitched-roof surface triangulation, Möller–Trumbore ray intersection,
//! vertical gable-curtain closure, and planar shadow projection.

use crate::{
    EPS_DIR, EPS_LENGTH, EPS_SIN, PolygonWithHoles, RayHit, RaySegmentHit, Vec2, Vec3,
    ray_vs_segment_2d, signed_area,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Triangle3 {
    pub a: Vec3,
    pub b: Vec3,
    pub c: Vec3,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RoofMesh {
    pub triangles: Vec<Triangle3>,
    pub edges_3d: Vec<(Vec3, Vec3)>,
}

fn sub3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        e: a.e - b.e,
        n: a.n - b.n,
        u: a.u - b.u,
    }
}

fn cross3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        e: a.n * b.u - a.u * b.n,
        n: a.u * b.e - a.e * b.u,
        u: a.e * b.n - a.n * b.e,
    }
}

fn dot3(a: Vec3, b: Vec3) -> f64 {
    a.e * b.e + a.n * b.n + a.u * b.u
}

fn cross2(o: Vec2, a: Vec2, b: Vec2) -> f64 {
    (a.e - o.e) * (b.n - o.n) - (a.n - o.n) * (b.e - o.e)
}

fn point_in_tri_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let c1 = cross2(a, b, p);
    let c2 = cross2(b, c, p);
    let c3 = cross2(c, a, p);
    let eps = 1e-9;
    let has_neg = (c1 < -eps) || (c2 < -eps) || (c3 < -eps);
    let has_pos = (c1 > eps) || (c2 > eps) || (c3 > eps);
    !(has_neg && has_pos)
}

/// Newell normal of a 3D polygon ring to pick the best 2D projection axis for ear-clipping.
fn newell_normal(poly: &[Vec3]) -> Vec3 {
    let mut n = Vec3 {
        e: 0.0,
        n: 0.0,
        u: 0.0,
    };
    let len = poly.len();
    for i in 0..len {
        let curr = poly[i];
        let next = poly[(i + 1) % len];
        n.e += (curr.n - next.n) * (curr.u + next.u);
        n.n += (curr.u - next.u) * (curr.e + next.e);
        n.u += (curr.e - next.e) * (curr.n + next.n);
    }
    n
}

fn project_to_dominant_2d(poly: &[Vec3]) -> Vec<Vec2> {
    let n = newell_normal(poly);
    let ae = n.e.abs();
    let an = n.n.abs();
    let au = n.u.abs();
    if au >= ae && au >= an {
        poly.iter().map(|v| Vec2 { e: v.e, n: v.n }).collect()
    } else if ae >= an {
        poly.iter().map(|v| Vec2 { e: v.n, n: v.u }).collect()
    } else {
        poly.iter().map(|v| Vec2 { e: v.u, n: v.e }).collect()
    }
}

/// Deterministic ear-clipping triangulation of a single 3D planar polygon ring.
pub fn triangulate_ring_3d(ring: &[Vec3]) -> Vec<Triangle3> {
    if ring.len() < 3 {
        return Vec::new();
    }
    if ring.len() == 3 {
        return vec![Triangle3 {
            a: ring[0],
            b: ring[1],
            c: ring[2],
        }];
    }

    let pts2 = project_to_dominant_2d(ring);
    let area = signed_area(&pts2);
    let mut indices: Vec<usize> = (0..ring.len()).collect();
    if area < 0.0 {
        indices.reverse();
    }

    let mut tris = Vec::with_capacity(ring.len() - 2);
    let mut guard = indices.len() * indices.len() + 4;
    while indices.len() > 3 && guard > 0 {
        guard -= 1;
        let m = indices.len();
        let mut clipped = false;
        for k in 0..m {
            let i_prev = indices[(k + m - 1) % m];
            let i_curr = indices[k];
            let i_next = indices[(k + 1) % m];
            let a = pts2[i_prev];
            let b = pts2[i_curr];
            let c = pts2[i_next];
            if cross2(a, b, c) <= 1e-12 {
                continue;
            }
            let any_inside = indices.iter().any(|&idx| {
                idx != i_prev
                    && idx != i_curr
                    && idx != i_next
                    && point_in_tri_2d(pts2[idx], a, b, c)
            });
            if !any_inside {
                tris.push(Triangle3 {
                    a: ring[i_prev],
                    b: ring[i_curr],
                    c: ring[i_next],
                });
                indices.remove(k);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Degenerate/collinear fallback: fan from remaining vertices.
            for k in 1..(indices.len() - 1) {
                tris.push(Triangle3 {
                    a: ring[indices[0]],
                    b: ring[indices[k]],
                    c: ring[indices[k + 1]],
                });
            }
            return tris;
        }
    }
    if indices.len() == 3 {
        tris.push(Triangle3 {
            a: ring[indices[0]],
            b: ring[indices[1]],
            c: ring[indices[2]],
        });
    }
    tris
}

/// Build a [`RoofMesh`] from unclosed 3D ENU roof surface outer rings.
pub fn build_roof_mesh(polygons_3d: &[Vec<Vec3>]) -> RoofMesh {
    let mut triangles = Vec::new();
    let mut edges_3d = Vec::new();
    for ring in polygons_3d {
        if ring.len() < 3 {
            continue;
        }
        triangles.extend(triangulate_ring_3d(ring));
        let mut j = ring.len() - 1;
        for i in 0..ring.len() {
            edges_3d.push((ring[j], ring[i]));
            j = i;
        }
    }
    RoofMesh {
        triangles,
        edges_3d,
    }
}

/// Double-sided Möller–Trumbore 3D ray-vs-triangle intersection (`t > EPS_LENGTH`).
pub fn ray_vs_triangle_3d(origin: Vec3, dir: Vec3, tri: &Triangle3) -> RayHit {
    let e1 = sub3(tri.b, tri.a);
    let e2 = sub3(tri.c, tri.a);
    let pvec = cross3(dir, e2);
    let det = dot3(e1, pvec);
    if det.abs() < EPS_DIR * EPS_LENGTH {
        return RayHit::Miss;
    }
    let inv_det = 1.0 / det;
    let tvec = sub3(origin, tri.a);
    let u = dot3(tvec, pvec) * inv_det;
    let bary_eps = 1e-9;
    if u < -bary_eps || u > 1.0 + bary_eps {
        return RayHit::Miss;
    }
    let qvec = cross3(tvec, e1);
    let v = dot3(dir, qvec) * inv_det;
    if v < -bary_eps || u + v > 1.0 + bary_eps {
        return RayHit::Miss;
    }
    let t = dot3(e2, qvec) * inv_det;
    if t <= EPS_LENGTH {
        return RayHit::Miss;
    }
    RayHit::Hit { t }
}

/// 3D ray against a [`RoofMesh`] plus vertical gable/curtain walls down to `eaves_height`.
pub fn ray_vs_roof_mesh(origin: Vec3, dir: Vec3, roof: &RoofMesh, eaves_height: f64) -> RayHit {
    let mut best = f64::INFINITY;
    for tri in &roof.triangles {
        if let RayHit::Hit { t } = ray_vs_triangle_3d(origin, dir, tri)
            && t < best
        {
            best = t;
        }
    }

    let o2 = Vec2 {
        e: origin.e,
        n: origin.n,
    };
    let d2 = Vec2 { e: dir.e, n: dir.n };
    for &(a, b) in &roof.edges_3d {
        if a.u.max(b.u) <= eaves_height + EPS_LENGTH {
            continue;
        }
        let a2 = Vec2 { e: a.e, n: a.n };
        let b2 = Vec2 { e: b.e, n: b.n };
        if let RaySegmentHit::Hit { t, s } = ray_vs_segment_2d(o2, d2, a2, b2)
            && t > EPS_LENGTH
            && t < best
        {
            let s_clamped = s.clamp(0.0, 1.0);
            let edge_u = a.u + s_clamped * (b.u - a.u);
            let ray_u = origin.u + t * dir.u;
            if ray_u >= eaves_height - EPS_LENGTH && ray_u <= edge_u + EPS_LENGTH {
                best = t;
            }
        }
    }

    if best.is_finite() {
        RayHit::Hit { t: best }
    } else {
        RayHit::Miss
    }
}

/// Project a 3D [`RoofMesh`] and its gable curtains onto horizontal plane `u = plane_height`.
pub fn project_roof_mesh_shadow(
    roof: &RoofMesh,
    eaves_height: f64,
    sun_dir: Vec3,
    plane_height: f64,
) -> Vec<PolygonWithHoles> {
    if sun_dir.u <= EPS_SIN {
        return Vec::new();
    }
    let proj = |v: Vec3| -> Vec2 {
        let h = v.u.max(plane_height);
        let k = (h - plane_height) / sun_dir.u;
        Vec2 {
            e: v.e - sun_dir.e * k,
            n: v.n - sun_dir.n * k,
        }
    };
    let min_area = EPS_LENGTH * EPS_LENGTH;
    let mut pieces = Vec::new();

    for tri in &roof.triangles {
        if tri.a.u.max(tri.b.u).max(tri.c.u) <= plane_height + EPS_LENGTH {
            continue;
        }
        let outer = vec![proj(tri.a), proj(tri.b), proj(tri.c)];
        if signed_area(&outer).abs() > min_area {
            pieces.push(PolygonWithHoles {
                outer,
                holes: Vec::new(),
            });
        }
    }

    let base_u = eaves_height.max(plane_height);
    for &(a, b) in &roof.edges_3d {
        if a.u.max(b.u) <= base_u + EPS_LENGTH {
            continue;
        }
        let ae = Vec3 {
            e: a.e,
            n: a.n,
            u: base_u,
        };
        let be = Vec3 {
            e: b.e,
            n: b.n,
            u: base_u,
        };
        let outer = vec![proj(ae), proj(be), proj(b), proj(a)];
        if signed_area(&outer).abs() > min_area {
            pieces.push(PolygonWithHoles {
                outer,
                holes: Vec::new(),
            });
        }
    }

    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::point_in_polygon;
    use std::f64::consts::FRAC_PI_4;

    fn gabled_roof_mesh() -> RoofMesh {
        // 10 m x 10 m house [-5..5] x [-5..5], eaves at u = 3 m, E-W ridge along n = 0 at u = 9 m.
        let south_slope = vec![
            Vec3 {
                e: -5.0,
                n: -5.0,
                u: 3.0,
            },
            Vec3 {
                e: 5.0,
                n: -5.0,
                u: 3.0,
            },
            Vec3 {
                e: 5.0,
                n: 0.0,
                u: 9.0,
            },
            Vec3 {
                e: -5.0,
                n: 0.0,
                u: 9.0,
            },
        ];
        let north_slope = vec![
            Vec3 {
                e: 5.0,
                n: 5.0,
                u: 3.0,
            },
            Vec3 {
                e: -5.0,
                n: 5.0,
                u: 3.0,
            },
            Vec3 {
                e: -5.0,
                n: 0.0,
                u: 9.0,
            },
            Vec3 {
                e: 5.0,
                n: 0.0,
                u: 9.0,
            },
        ];
        build_roof_mesh(&[south_slope, north_slope])
    }

    #[test]
    fn gabled_roof_ridge_and_gable_ray_and_shadow_duality() {
        let roof = gabled_roof_mesh();
        assert_eq!(roof.triangles.len(), 4);

        // 1. Sun at 45 deg due South: flat eaves (3 m at n = +5) only reaches n = 8 m,
        //    whereas 9 m ridge at n = 0 casts shadow to n = 0 + 9 / tan(45°) = 9.0 m!
        let s = FRAC_PI_4.sin();
        let sun_south = Vec3 {
            e: 0.0,
            n: -s,
            u: s,
        };
        assert!(matches!(
            ray_vs_roof_mesh(
                Vec3 {
                    e: 0.0,
                    n: 8.8,
                    u: 0.0
                },
                sun_south,
                &roof,
                3.0
            ),
            RayHit::Hit { .. }
        ));
        assert_eq!(
            ray_vs_roof_mesh(
                Vec3 {
                    e: 0.0,
                    n: 9.2,
                    u: 0.0
                },
                sun_south,
                &roof,
                3.0
            ),
            RayHit::Miss
        );

        let pieces_s = project_roof_mesh_shadow(&roof, 3.0, sun_south, 0.0);
        assert!(
            pieces_s
                .iter()
                .any(|p| point_in_polygon(p, Vec2 { e: 0.0, n: 8.8 }))
        );
        assert!(
            !pieces_s
                .iter()
                .any(|p| point_in_polygon(p, Vec2 { e: 0.0, n: 9.2 }))
        );

        // 2. Sun at 45 deg due West (`dir = (-s, 0, s)`): East gable triangle at e = +5 casts a
        //    pointed triangular apex to e = 5 + 9 = 14 m at n = 0, tapering to e = 5 + 3 = 8 m at n = ±5!
        let sun_west = Vec3 {
            e: -s,
            n: 0.0,
            u: s,
        };
        let pieces_w = project_roof_mesh_shadow(&roof, 3.0, sun_west, 0.0);

        // Apex centerline (n = 0, e = 13.5 m): inside triangular gable shadow AND blocked by 3D roof/curtain!
        assert!(matches!(
            ray_vs_roof_mesh(
                Vec3 {
                    e: 13.5,
                    n: 0.0,
                    u: 0.0
                },
                sun_west,
                &roof,
                3.0
            ),
            RayHit::Hit { .. }
        ));
        assert!(
            pieces_w
                .iter()
                .any(|p| point_in_polygon(p, Vec2 { e: 13.5, n: 0.0 }))
        );

        // Off-apex flank (n = 4.0, e = 11.0 m): gable height at n = 4 is 3 + 6 * (1 - 4/5) = 4.2 m,
        // so shadow reaches only e = 5 + 4.2 = 9.2 m -> (11.0, 4.0) is LIT!
        assert_eq!(
            ray_vs_roof_mesh(
                Vec3 {
                    e: 11.0,
                    n: 4.0,
                    u: 0.0
                },
                sun_west,
                &roof,
                3.0
            ),
            RayHit::Miss
        );
        assert!(
            !pieces_w
                .iter()
                .any(|p| point_in_polygon(p, Vec2 { e: 11.0, n: 4.0 }))
        );
    }
}
