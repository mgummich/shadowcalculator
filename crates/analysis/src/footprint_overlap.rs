//! Metric footprint IoU sampler (24x24 grid over bbox intersection + exact shoelace areas).

use opensun_data_model::{Footprint, Position, SceneOrigin};
use opensun_geometry::{
    LonLatDeg, PolygonWithHoles, Ring, Vec2, lon_lat_to_enu, point_in_polygon, signed_area,
};

const GRID: usize = 24;

#[derive(Debug, Clone)]
pub struct MetricFootprint {
    pub parts: Vec<PolygonWithHoles>,
    pub min: Vec2,
    pub max: Vec2,
    pub centroid: Vec2,
    pub area: f64,
}

fn to_ring(origin: SceneOrigin, positions: &[Position]) -> Ring {
    let o = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    let n = positions.len().saturating_sub(1);
    let mut out = Vec::with_capacity(n);
    for p in &positions[..n] {
        out.push(lon_lat_to_enu(
            o,
            LonLatDeg {
                lon: p[0],
                lat: p[1],
            },
        ));
    }
    out
}

fn to_part(origin: SceneOrigin, rings: &[Vec<Position>]) -> PolygonWithHoles {
    PolygonWithHoles {
        outer: to_ring(origin, &rings[0]),
        holes: rings[1..].iter().map(|r| to_ring(origin, r)).collect(),
    }
}

pub fn to_metric_footprint(origin: SceneOrigin, footprint: &Footprint) -> MetricFootprint {
    let parts: Vec<PolygonWithHoles> = match footprint {
        Footprint::Polygon(rings) => vec![to_part(origin, rings)],
        Footprint::MultiPolygon(polys) => polys.iter().map(|rings| to_part(origin, rings)).collect(),
    };

    let mut min_e = f64::INFINITY;
    let mut min_n = f64::INFINITY;
    let mut max_e = f64::NEG_INFINITY;
    let mut max_n = f64::NEG_INFINITY;
    let mut sum_e = 0.0;
    let mut sum_n = 0.0;
    let mut count = 0usize;

    for part in &parts {
        for v in &part.outer {
            if v.e < min_e {
                min_e = v.e;
            }
            if v.n < min_n {
                min_n = v.n;
            }
            if v.e > max_e {
                max_e = v.e;
            }
            if v.n > max_n {
                max_n = v.n;
            }
            sum_e += v.e;
            sum_n += v.n;
            count += 1;
        }
    }

    let mut area = 0.0;
    for part in &parts {
        area += signed_area(&part.outer).abs();
        for hole in &part.holes {
            area -= signed_area(hole).abs();
        }
    }

    let denom = (count.max(1)) as f64;
    MetricFootprint {
        parts,
        min: Vec2 { e: min_e, n: min_n },
        max: Vec2 { e: max_e, n: max_n },
        area,
        centroid: Vec2 {
            e: sum_e / denom,
            n: sum_n / denom,
        },
    }
}

fn contains(f: &MetricFootprint, p: Vec2) -> bool {
    f.parts.iter().any(|part| point_in_polygon(part, p))
}

pub fn centroid_distance_metres(a: &MetricFootprint, b: &MetricFootprint) -> f64 {
    (a.centroid.e - b.centroid.e).hypot(a.centroid.n - b.centroid.n)
}

pub fn bounds_disjoint(a: &MetricFootprint, b: &MetricFootprint) -> bool {
    a.max.e < b.min.e || b.max.e < a.min.e || a.max.n < b.min.n || b.max.n < a.min.n
}

pub fn footprint_iou(a: &MetricFootprint, b: &MetricFootprint) -> f64 {
    if bounds_disjoint(a, b) || a.area <= 0.0 || b.area <= 0.0 {
        return 0.0;
    }
    let area_ratio = a.area.min(b.area) / a.area.max(b.area);

    let min_e = a.min.e.max(b.min.e);
    let min_n = a.min.n.max(b.min.n);
    let max_e = a.max.e.min(b.max.e);
    let max_n = a.max.n.min(b.max.n);
    let box_area = (max_e - min_e) * (max_n - min_n);
    if !box_area.is_finite() || box_area <= 0.0 {
        return 0.0;
    }

    let step_e = (max_e - min_e) / (GRID as f64);
    let step_n = (max_n - min_n) / (GRID as f64);
    let mut in_both = 0usize;
    for i in 0..GRID {
        let e = min_e + (i as f64 + 0.5) * step_e;
        for j in 0..GRID {
            let p = Vec2 {
                e,
                n: min_n + (j as f64 + 0.5) * step_n,
            };
            if contains(a, p) && contains(b, p) {
                in_both += 1;
            }
        }
    }
    let intersection = (in_both as f64 / ((GRID * GRID) as f64)) * box_area;
    let union = a.area + b.area - intersection;
    if !union.is_finite() || union <= 0.0 {
        return 0.0;
    }
    (intersection / union).min(area_ratio)
}
