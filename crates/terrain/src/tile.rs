//! Standard XYZ / slippy-map Web Mercator tile maths (EPSG:3857, spherical).
//! Pure functions; degrees in/out because slippy-map tile schemes are defined in degrees.

use opensun_geometry::LonLatDeg;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Web Mercator is undefined at the poles; the scheme is cut at this latitude.
pub const MAX_MERCATOR_LAT_DEG: f64 = 85.051_128_779_806_6;

/// Fractional slippy-map tile coordinate at zoom `z`.
/// The integer part is the tile index and the fractional part is the position within it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FracTile {
    pub z: u32,
    pub x: f64,
    pub y: f64,
}

/// Integer slippy-map tile coordinate at zoom `z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tile {
    pub z: u32,
    pub x: i64,
    pub y: i64,
}

impl Tile {
    pub fn to_frac(self) -> FracTile {
        self.into()
    }
}

impl From<Tile> for FracTile {
    fn from(tile: Tile) -> Self {
        Self {
            z: tile.z,
            x: tile.x as f64,
            y: tile.y as f64,
        }
    }
}

/// WGS84 lon/lat (degrees) -> fractional tile coordinate at zoom `z`. Latitude is clamped.
pub fn lon_lat_to_tile_fraction(lon_deg: f64, lat_deg: f64, z: u32) -> FracTile {
    let n = 2.0_f64.powi(z as i32);
    let lat = lat_deg.clamp(-MAX_MERCATOR_LAT_DEG, MAX_MERCATOR_LAT_DEG);
    let lat_rad = (lat * PI) / 180.0;
    FracTile {
        z,
        x: ((lon_deg + 180.0) / 360.0) * n,
        y: ((1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / PI) / 2.0) * n,
    }
}

/// WGS84 lon/lat (degrees) -> containing integer tile at zoom `z`.
pub fn lon_lat_to_tile(lon_deg: f64, lat_deg: f64, z: u32) -> Tile {
    let f = lon_lat_to_tile_fraction(lon_deg, lat_deg, z);
    Tile {
        z,
        x: f.x.floor() as i64,
        y: f.y.floor() as i64,
    }
}

/// Tile coordinate (integer [`Tile`] or fractional [`FracTile`]) -> WGS84 lon/lat (degrees).
/// Inverse of [`lon_lat_to_tile_fraction`]. For integer `x`/`y` this is the tile's north-west corner.
pub fn tile_to_lon_lat(tile: impl Into<FracTile>) -> LonLatDeg {
    let tile = tile.into();
    let n = 2.0_f64.powi(tile.z as i32);
    let lat_rad = (PI * (1.0 - (2.0 * tile.y) / n)).sinh().atan();
    LonLatDeg {
        lon: (tile.x / n) * 360.0 - 180.0,
        lat: (lat_rad * 180.0) / PI,
    }
}

/// Pixel centre `(px + 0.5, py + 0.5)` inside a tile -> WGS84 lon/lat (degrees).
/// `px`/`py` are integer pixel indices in `0..tile_size`, origin north-west.
pub fn tile_pixel_to_lon_lat(tile: Tile, px: u32, py: u32, tile_size: u32) -> LonLatDeg {
    let size = f64::from(tile_size);
    tile_to_lon_lat(FracTile {
        z: tile.z,
        x: tile.x as f64 + (f64::from(px) + 0.5) / size,
        y: tile.y as f64 + (f64::from(py) + 0.5) / size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Independent transcription of the standard slippy-map formula (OSM wiki).
    fn reference_tile(lon: f64, lat: f64, z: u32) -> (i64, i64) {
        let n = 2.0_f64.powi(z as i32);
        let lat_rad = (lat * PI) / 180.0;
        let x = (((lon + 180.0) / 360.0) * n).floor() as i64;
        let y = (((1.0 - lat_rad.tan().asinh() / PI) / 2.0) * n).floor() as i64;
        (x, y)
    }

    fn assert_close(actual: f64, expected: f64, decimals: i32) {
        let tol = 0.5 * 10.0_f64.powi(-decimals);
        assert!(
            (actual - expected).abs() < tol,
            "expected {actual} to be within {tol} of {expected}"
        );
    }

    #[test]
    fn z0_is_one_tile_for_the_whole_world() {
        for (lon, lat) in [(0.0, 0.0), (-179.9, 84.0), (179.9, -84.0), (13.4, 52.5)] {
            assert_eq!(lon_lat_to_tile(lon, lat, 0), Tile { z: 0, x: 0, y: 0 });
        }
    }

    #[test]
    fn z1_splits_into_four_expected_quadrants() {
        assert_eq!(lon_lat_to_tile(-90.0, 45.0, 1), Tile { z: 1, x: 0, y: 0 });
        assert_eq!(lon_lat_to_tile(90.0, 45.0, 1), Tile { z: 1, x: 1, y: 0 });
        assert_eq!(lon_lat_to_tile(-90.0, -45.0, 1), Tile { z: 1, x: 0, y: 1 });
        assert_eq!(lon_lat_to_tile(90.0, -45.0, 1), Tile { z: 1, x: 1, y: 1 });
    }

    #[test]
    fn matches_known_z14_tile_for_brandenburg_gate() {
        // 13.377704 E, 52.516275 N -> 14/8800/5373
        assert_eq!(
            lon_lat_to_tile(13.377_704, 52.516_275, 14),
            Tile {
                z: 14,
                x: 8800,
                y: 5373
            }
        );
    }

    #[test]
    fn agrees_with_reference_slippy_map_formula_across_zooms_and_places() {
        let places = [
            (13.377_704, 52.516_275),
            (-74.0445, 40.6892),
            (151.2153, -33.8568),
            (0.0, 0.0),
            (-179.5, 84.9),
            (178.2, -84.9),
        ];
        for (lon, lat) in places {
            for z in [0, 1, 5, 10, 14, 18] {
                let got = lon_lat_to_tile(lon, lat, z);
                assert_eq!((got.x, got.y), reference_tile(lon, lat, z));
            }
        }
    }

    #[test]
    fn round_trips_fractional_tile_coordinates_back_to_lon_lat() {
        for (lon, lat) in [
            (13.377_704, 52.516_275),
            (-122.4194, 37.7749),
            (151.2153, -33.8568),
        ] {
            let f = lon_lat_to_tile_fraction(lon, lat, 14);
            let back = tile_to_lon_lat(f);
            assert_close(back.lon, lon, 10);
            assert_close(back.lat, lat, 10);
        }
    }

    #[test]
    fn places_pixel_centres_inside_their_tile() {
        let tile = Tile {
            z: 14,
            x: 8800,
            y: 5373,
        };
        let nw = tile_to_lon_lat(tile);
        let se = tile_to_lon_lat(Tile {
            z: 14,
            x: 8801,
            y: 5374,
        });
        let p = tile_pixel_to_lon_lat(tile, 0, 0, 256);
        assert!(p.lon > nw.lon);
        assert!(p.lat < nw.lat);
        let q = tile_pixel_to_lon_lat(tile, 255, 255, 256);
        assert!(q.lon < se.lon);
        assert!(q.lat > se.lat);
        let r = tile_pixel_to_lon_lat(tile, 1, 0, 256);
        assert_close(r.lon - p.lon, (se.lon - nw.lon) / 256.0, 12);
    }
}
