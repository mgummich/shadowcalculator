//! Pure spatial primitives (`opensun-geometry`): WGS84 <-> ENU tangent plane,
//! polygons with holes, ray-vs-prism intersection, and planar shadow projection.

pub mod enu;
pub mod epsilon;
pub mod polygon;
pub mod ray;
pub mod roof3d;
pub mod shadow;

pub use enu::{enu_to_lon_lat, lon_lat_to_enu};
pub use epsilon::{EPS_DIR, EPS_LENGTH, EPS_SIN};
pub use polygon::{
    PointRingLocation, locate_point_in_ring, point_in_polygon, point_on_segment, signed_area,
};
pub use ray::{RayHit, RaySegmentHit, ray_vs_prism, ray_vs_segment_2d};
pub use roof3d::{
    RoofMesh, Triangle3, build_roof_mesh, project_roof_mesh_shadow, ray_vs_roof_mesh,
    ray_vs_triangle_3d, triangulate_ring_3d,
};
pub use shadow::{PrismShadow, ShadowSkipReason, point_in_projected_shadow, project_prism_shadow};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LonLatDeg {
    pub lon: f64,
    pub lat: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    pub e: f64,
    pub n: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub e: f64,
    pub n: f64,
    pub u: f64,
}

pub type Ring = Vec<Vec2>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolygonWithHoles {
    pub outer: Ring,
    pub holes: Vec<Ring>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prism {
    pub footprint: PolygonWithHoles,
    pub base_height: f64,
    pub roof_height: f64,
}

/// Convert a GeoJSON-like `[lon, lat, ...]` coordinate ring into an open local-ENU [`Ring`],
/// stripping any closing duplicate vertex and rejecting non-finite or `< 2`-element positions.
pub fn positions_to_enu_ring<P: AsRef<[f64]>>(
    origin: LonLatDeg,
    positions: &[P],
) -> Result<Ring, &'static str> {
    let n = positions.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    for p in positions {
        let coords = p.as_ref();
        if coords.len() < 2 || !coords[0].is_finite() || !coords[1].is_finite() {
            return Err("polygon ring contains invalid position");
        }
    }
    let first = positions[0].as_ref();
    let last = positions[n - 1].as_ref();
    let closed = n >= 2 && last[0] == first[0] && last[1] == first[1];
    let count = if closed { n - 1 } else { n };
    let mut ring = Vec::with_capacity(count);
    for p in &positions[..count] {
        let coords = p.as_ref();
        ring.push(lon_lat_to_enu(
            origin,
            LonLatDeg {
                lon: coords[0],
                lat: coords[1],
            },
        ));
    }
    Ok(ring)
}
