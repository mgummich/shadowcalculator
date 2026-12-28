//! Exact WGS84 ECEF tangent-plane ENU projection and Bowring inverse.

use crate::{LonLatDeg, Vec2};
use std::f64::consts::PI;

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
const B: f64 = A * (1.0 - F);
const E2: f64 = F * (2.0 - F);
const EP2: f64 = (A * A - B * B) / (B * B);
const DEG: f64 = PI / 180.0;

#[derive(Clone, Copy)]
struct Ecef {
    x: f64,
    y: f64,
    z: f64,
}

fn geodetic_to_ecef(lat_rad: f64, lon_rad: f64) -> Ecef {
    let sin_lat = lat_rad.sin();
    let cos_lat = lat_rad.cos();
    let n = A / (1.0 - E2 * sin_lat * sin_lat).sqrt();
    let r = n * cos_lat;
    Ecef {
        x: r * lon_rad.cos(),
        y: r * lon_rad.sin(),
        z: n * (1.0 - E2) * sin_lat,
    }
}

fn ecef_to_geodetic(p: Ecef) -> (f64, f64) {
    let pr = (p.x * p.x + p.y * p.y).sqrt();
    let theta = (p.z * A).atan2(pr * B);
    let sin_t = theta.sin();
    let cos_t = theta.cos();
    let lat_rad = (p.z + EP2 * B * sin_t.powi(3)).atan2(pr - E2 * A * cos_t.powi(3));
    let lon_rad = p.y.atan2(p.x);
    (lat_rad, lon_rad)
}

struct OriginBasis {
    ecef: Ecef,
    sin_lat: f64,
    cos_lat: f64,
    sin_lon: f64,
    cos_lon: f64,
}

fn basis(origin: LonLatDeg) -> OriginBasis {
    let lat_rad = origin.lat * DEG;
    let lon_rad = origin.lon * DEG;
    OriginBasis {
        ecef: geodetic_to_ecef(lat_rad, lon_rad),
        sin_lat: lat_rad.sin(),
        cos_lat: lat_rad.cos(),
        sin_lon: lon_rad.sin(),
        cos_lon: lon_rad.cos(),
    }
}

/// WGS84 lon/lat (degrees) -> local ENU horizontal offset (metres) from `origin`.
pub fn lon_lat_to_enu(origin: LonLatDeg, lon_lat: LonLatDeg) -> Vec2 {
    let o = basis(origin);
    let p = geodetic_to_ecef(lon_lat.lat * DEG, lon_lat.lon * DEG);
    let dx = p.x - o.ecef.x;
    let dy = p.y - o.ecef.y;
    let dz = p.z - o.ecef.z;
    Vec2 {
        e: -o.sin_lon * dx + o.cos_lon * dy,
        n: -o.sin_lat * o.cos_lon * dx - o.sin_lat * o.sin_lon * dy + o.cos_lat * dz,
    }
}

/// Local ENU horizontal offset (metres) from `origin` -> WGS84 lon/lat (degrees).
pub fn enu_to_lon_lat(origin: LonLatDeg, enu: Vec2) -> LonLatDeg {
    let o = basis(origin);
    let x = o.ecef.x - o.sin_lon * enu.e - o.sin_lat * o.cos_lon * enu.n;
    let y = o.ecef.y + o.cos_lon * enu.e - o.sin_lat * o.sin_lon * enu.n;
    let z = o.ecef.z + o.cos_lat * enu.n;
    let (lat_rad, lon_rad) = ecef_to_geodetic(Ecef { x, y, z });
    LonLatDeg {
        lon: lon_rad / DEG,
        lat: lat_rad / DEG,
    }
}
