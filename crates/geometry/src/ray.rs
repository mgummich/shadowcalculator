//! 2D ray-vs-segment and 3D ray-vs-prism intersection.

use crate::{EPS_DIR, EPS_LENGTH, Prism, Vec2, Vec3, point_in_polygon};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RayHit {
    Hit { t: f64 },
    Miss,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RaySegmentHit {
    Hit { t: f64, s: f64 },
    Miss,
}

/// 2D ray (`origin + t * dir`, `t >= 0`) against segment `a-b`.
pub fn ray_vs_segment_2d(origin: Vec2, dir: Vec2, a: Vec2, b: Vec2) -> RaySegmentHit {
    let se = b.e - a.e;
    let sn = b.n - a.n;
    let den = se * -dir.n + sn * dir.e;
    if den.abs() < EPS_LENGTH {
        return RaySegmentHit::Miss;
    }
    let oe = origin.e - a.e;
    let on = origin.n - a.n;
    let t = (se * on - sn * oe) / den;
    let s = (oe * -dir.n + on * dir.e) / den;
    if t < -EPS_LENGTH {
        return RaySegmentHit::Miss;
    }
    if s < -EPS_LENGTH || s > 1.0 + EPS_LENGTH {
        return RaySegmentHit::Miss;
    }
    RaySegmentHit::Hit {
        t: t.max(0.0),
        s,
    }
}

/// 3D ray against a vertical prism (`base_height..roof_height`).
pub fn ray_vs_prism(origin: Vec3, dir: Vec3, prism: &Prism) -> RayHit {
    let o2 = Vec2 {
        e: origin.e,
        n: origin.n,
    };
    let d2 = Vec2 { e: dir.e, n: dir.n };
    let base_height = prism.base_height;
    let roof_height = prism.roof_height;
    let mut best = f64::INFINITY;

    let mut check_walls = |ring: &[Vec2]| {
        if ring.is_empty() {
            return;
        }
        let mut j = ring.len() - 1;
        for i in 0..ring.len() {
            let a = ring[j];
            let b = ring[i];
            if let RaySegmentHit::Hit { t, .. } = ray_vs_segment_2d(o2, d2, a, b) {
                let u = origin.u + t * dir.u;
                if u >= base_height - EPS_LENGTH && u <= roof_height + EPS_LENGTH && t < best {
                    best = t;
                }
            }
            j = i;
        }
    };

    check_walls(&prism.footprint.outer);
    for hole in &prism.footprint.holes {
        check_walls(hole);
    }

    if dir.u.abs() >= EPS_DIR {
        let mut check_plane = |height: f64| {
            let t = (height - origin.u) / dir.u;
            if t < -EPS_LENGTH || t >= best {
                return;
            }
            let p = Vec2 {
                e: origin.e + t * dir.e,
                n: origin.n + t * dir.n,
            };
            if point_in_polygon(&prism.footprint, p) {
                best = t.max(0.0);
            }
        };

        let on_roof = (origin.u - roof_height).abs() < EPS_LENGTH;
        let on_base = (origin.u - base_height).abs() < EPS_LENGTH;
        if !on_roof || dir.u < 0.0 {
            check_plane(roof_height);
        }
        if !on_base || dir.u > 0.0 {
            check_plane(base_height);
        }
    }

    if best.is_finite() {
        RayHit::Hit { t: best }
    } else {
        RayHit::Miss
    }
}
