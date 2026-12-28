//! Shoelace signed area and crossing-number point-in-polygon with boundary band.

use crate::{EPS_LENGTH, PolygonWithHoles, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointRingLocation {
    Inside,
    Outside,
    Boundary,
}

/// Shoelace signed area, square metres. Positive = counter-clockwise in ENU.
pub fn signed_area(ring: &[Vec2]) -> f64 {
    if ring.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let a = ring[j];
        let b = ring[i];
        sum += a.e * b.n - b.e * a.n;
        j = i;
    }
    sum / 2.0
}

/// True if `p` is within `EPS_LENGTH` of segment `a-b`.
pub fn point_on_segment(a: Vec2, b: Vec2, p: Vec2) -> bool {
    let de = b.e - a.e;
    let dn = b.n - a.n;
    let len2 = de * de + dn * dn;
    if len2 < EPS_LENGTH * EPS_LENGTH {
        let pe = p.e - a.e;
        let pn = p.n - a.n;
        return pe * pe + pn * pn < EPS_LENGTH * EPS_LENGTH;
    }
    let cross = de * (p.n - a.n) - dn * (p.e - a.e);
    if cross * cross > EPS_LENGTH * EPS_LENGTH * len2 {
        return false;
    }
    let dot = (p.e - a.e) * de + (p.n - a.n) * dn;
    let slack = EPS_LENGTH * len2.sqrt();
    dot >= -slack && dot <= len2 + slack
}

pub fn locate_point_in_ring(ring: &[Vec2], p: Vec2) -> PointRingLocation {
    if ring.is_empty() {
        return PointRingLocation::Outside;
    }
    let mut inside = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let a = ring[j];
        let b = ring[i];
        if point_on_segment(a, b, p) {
            return PointRingLocation::Boundary;
        }
        if (b.n > p.n) != (a.n > p.n) {
            let e_at = ((a.e - b.e) * (p.n - b.n)) / (a.n - b.n) + b.e;
            if p.e < e_at {
                inside = !inside;
            }
        }
        j = i;
    }
    if inside {
        PointRingLocation::Inside
    } else {
        PointRingLocation::Outside
    }
}

/// Point-in-polygon with holes; outer and hole boundaries count as inside.
pub fn point_in_polygon(poly: &PolygonWithHoles, p: Vec2) -> bool {
    match locate_point_in_ring(&poly.outer, p) {
        PointRingLocation::Boundary => return true,
        PointRingLocation::Outside => return false,
        PointRingLocation::Inside => {}
    }
    for hole in &poly.holes {
        match locate_point_in_ring(hole, p) {
            PointRingLocation::Boundary => return true,
            PointRingLocation::Inside => return false,
            PointRingLocation::Outside => {}
        }
    }
    true
}
