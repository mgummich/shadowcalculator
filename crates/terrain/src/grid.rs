//! Bilinear elevation sampling over a set of decoded DEM tiles at one zoom level.
//!
//! Coverage is explicit: if any tile that actually contributes to a sample's 2x2
//! neighbourhood is missing, the sample is a hole and returns a [`Failure::DataLimitation`].
//! Holes are never filled by extrapolation or by interpolating across the gap.
//! A neighbour whose bilinear weight is zero contributes nothing and is not read.

use crate::dem::DemTile;
use crate::tile::lon_lat_to_tile_fraction;
use opensun_data_model::{Failure, OpenSunResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElevationGrid {
    pub zoom: u32,
    /// Pixels per tile edge; every tile in `tiles` must match.
    pub tile_size: u32,
    /// Keyed by [`tile_key`], stored in a [`BTreeMap`] for deterministic iteration.
    pub tiles: BTreeMap<String, DemTile>,
}

/// Map key for a tile within one grid (the zoom is fixed by the grid).
pub fn tile_key(x: i64, y: i64) -> String {
    format!("{x}/{y}")
}

#[inline]
fn lookup_tile_no_alloc(
    tiles: &BTreeMap<String, DemTile>,
    tile_x: i64,
    tile_y: i64,
) -> Option<&DemTile> {
    let mut buf = [0_u8; 48];
    let len = {
        let mut cursor = &mut buf[..];
        write!(cursor, "{tile_x}/{tile_y}").ok()?;
        48 - cursor.len()
    };
    let key = std::str::from_utf8(&buf[..len]).ok()?;
    tiles.get(key)
}

/// Reusable bilinear elevation sampler that validates grid dimensions once and caches the most
/// recently accessed validated [`DemTile`], eliminating per-pixel heap allocations and repeated
/// `BTreeMap` string binary searches during horizon marches.
pub(crate) struct TileSampler<'a> {
    grid: &'a ElevationGrid,
    size: i64,
    size_f64: f64,
    size_usize: usize,
    expected_len: usize,
    world_pixels: i64,
    last_tile: Option<(i64, i64, &'a DemTile)>,
}

impl<'a> TileSampler<'a> {
    pub(crate) fn new(grid: &'a ElevationGrid) -> OpenSunResult<Self> {
        if grid.tile_size == 0 {
            return Err(Failure::malformed("grid tileSize must be > 0"));
        }
        let Some(tiles_per_axis) = 1_i64.checked_shl(grid.zoom) else {
            return Err(Failure::malformed(format!(
                "grid zoom {} is out of range",
                grid.zoom
            )));
        };
        let size = i64::from(grid.tile_size);
        let Some(world_pixels) = tiles_per_axis.checked_mul(size) else {
            return Err(Failure::malformed(format!(
                "grid dimensions overflow at zoom {}",
                grid.zoom
            )));
        };
        let size_usize = grid.tile_size as usize;
        let Some(expected_len) = size_usize.checked_mul(size_usize) else {
            return Err(Failure::malformed("grid tile pixel count overflowed usize"));
        };
        Ok(Self {
            grid,
            size,
            size_f64: f64::from(grid.tile_size),
            size_usize,
            expected_len,
            world_pixels,
            last_tile: None,
        })
    }

    #[inline]
    pub(crate) fn sample(&mut self, lon_deg: f64, lat_deg: f64) -> OpenSunResult<f64> {
        if !lon_deg.is_finite() || !lat_deg.is_finite() {
            return Err(Failure::malformed("sample coordinates must be finite"));
        }
        let f = lon_lat_to_tile_fraction(lon_deg, lat_deg, self.grid.zoom);
        // Global pixel coordinates shifted by half a pixel: sample values live at
        // pixel centres, so pixel i has centre coordinate i.
        let gx = f.x * self.size_f64 - 0.5;
        let gy = f.y * self.size_f64 - 0.5;
        let x0_f = gx.floor();
        let y0_f = gy.floor();
        let tx = gx - x0_f;
        let ty = gy - y0_f;
        let x0 = x0_f as i64;
        let y0 = y0_f as i64;

        let mut acc = 0.0;
        for dy in 0..=1_i64 {
            let wy_weight = if dy == 0 { 1.0 - ty } else { ty };
            if wy_weight == 0.0 {
                continue;
            }
            for dx in 0..=1_i64 {
                let wx_weight = if dx == 0 { 1.0 - tx } else { tx };
                let w = wx_weight * wy_weight;
                // Zero weight contributes nothing, so a missing tile there is not a hole.
                if w == 0.0 {
                    continue;
                }
                let h = self.pixel_at(x0 + dx, y0 + dy)?;
                acc += w * h;
            }
        }
        Ok(acc)
    }

    #[inline]
    fn pixel_at(&mut self, gx: i64, gy: i64) -> OpenSunResult<f64> {
        let wx = gx.rem_euclid(self.world_pixels);
        if gy < 0 || gy >= self.world_pixels {
            return Err(Failure::limitation(format!(
                "latitude outside the Web Mercator map at zoom {}",
                self.grid.zoom
            )));
        }
        let tile_x = wx.div_euclid(self.size);
        let tile_y = gy.div_euclid(self.size);
        let tile = match self.last_tile {
            Some((cx, cy, cached)) if cx == tile_x && cy == tile_y => cached,
            _ => {
                let Some(found) = lookup_tile_no_alloc(&self.grid.tiles, tile_x, tile_y) else {
                    return Err(Failure::limitation(format!(
                        "DEM hole: tile {}/{tile_x}/{tile_y} is missing",
                        self.grid.zoom
                    )));
                };
                if found.width != self.grid.tile_size || found.height != self.grid.tile_size {
                    return Err(Failure::malformed(format!(
                        "tile {}/{tile_x}/{tile_y} is {}x{}, grid tileSize is {}",
                        self.grid.zoom, found.width, found.height, self.grid.tile_size
                    )));
                }
                if found.heights.len() != self.expected_len {
                    return Err(Failure::malformed(format!(
                        "tile {}/{tile_x}/{tile_y} heights length {} != {}",
                        self.grid.zoom,
                        found.heights.len(),
                        self.expected_len
                    )));
                }
                self.last_tile = Some((tile_x, tile_y, found));
                found
            }
        };
        let px = (wx - tile_x * self.size) as usize;
        let py = (gy - tile_y * self.size) as usize;
        Ok(f64::from(tile.heights[py * self.size_usize + px]))
    }
}

/// Bilinear elevation in metres at a WGS84 lon/lat (degrees).
pub fn sample_elevation(grid: &ElevationGrid, lon_deg: f64, lat_deg: f64) -> OpenSunResult<f64> {
    if grid.tile_size == 0 {
        return Err(Failure::malformed("grid tileSize must be > 0"));
    }
    if !lon_deg.is_finite() || !lat_deg.is_finite() {
        return Err(Failure::malformed("sample coordinates must be finite"));
    }
    TileSampler::new(grid)?.sample(lon_deg, lat_deg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::{FracTile, Tile, lon_lat_to_tile, tile_pixel_to_lon_lat, tile_to_lon_lat};
    use opensun_geometry::LonLatDeg;

    const Z: u32 = 14;
    const SIZE: u32 = 8;

    fn make_grid(
        x0: i64,
        x1: i64,
        y0: i64,
        y1: i64,
        height_at: impl Fn(i64, i64) -> f32,
    ) -> ElevationGrid {
        let mut tiles = BTreeMap::new();
        for tx in x0..=x1 {
            for ty in y0..=y1 {
                let mut heights = vec![0.0_f32; (SIZE * SIZE) as usize];
                for py in 0..SIZE {
                    for px in 0..SIZE {
                        let idx = (py * SIZE + px) as usize;
                        heights[idx] = height_at(
                            tx * i64::from(SIZE) + i64::from(px),
                            ty * i64::from(SIZE) + i64::from(py),
                        );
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

    fn home_tile() -> Tile {
        lon_lat_to_tile(13.377_704, 52.516_275, Z)
    }

    fn at_pixel(gx: i64, gy: i64) -> LonLatDeg {
        let size = i64::from(SIZE);
        tile_pixel_to_lon_lat(
            Tile {
                z: Z,
                x: gx.div_euclid(size),
                y: gy.div_euclid(size),
            },
            gx.rem_euclid(size) as u32,
            gy.rem_euclid(size) as u32,
            SIZE,
        )
    }

    fn at_fraction(gx: f64, gy: f64) -> LonLatDeg {
        tile_to_lon_lat(FracTile {
            z: Z,
            x: (gx + 0.5) / f64::from(SIZE),
            y: (gy + 0.5) / f64::from(SIZE),
        })
    }

    fn assert_close(actual: f64, expected: f64, decimals: i32) {
        let tol = 0.5 * 10.0_f64.powi(-decimals);
        assert!(
            (actual - expected).abs() < tol,
            "expected {actual} to be within {tol} of {expected}"
        );
    }

    #[test]
    fn returns_exact_node_value_at_pixel_centre() {
        let home = home_tile();
        let ramp = make_grid(home.x - 1, home.x + 1, home.y - 1, home.y + 1, |gx, _| {
            (gx * 10) as f32
        });
        for (dx, dy) in [(0, 0), (3, 5), (7, 7)] {
            let gx = home.x * i64::from(SIZE) + dx;
            let gy = home.y * i64::from(SIZE) + dy;
            let p = at_pixel(gx, gy);
            let s = sample_elevation(&ramp, p.lon, p.lat).expect("valid sample");
            assert_close(s, (gx * 10) as f64, 6);
        }
    }

    #[test]
    fn returns_midpoint_value_halfway_along_linear_ramp() {
        let home = home_tile();
        let ramp = make_grid(home.x - 1, home.x + 1, home.y - 1, home.y + 1, |gx, _| {
            (gx * 10) as f32
        });
        let gx = (home.x * i64::from(SIZE) + 2) as f64;
        let gy = (home.y * i64::from(SIZE) + 2) as f64;
        let p = at_fraction(gx + 0.5, gy);
        let s = sample_elevation(&ramp, p.lon, p.lat).expect("valid sample");
        assert_close(s, (gx + 0.5) * 10.0, 4);
    }

    #[test]
    fn interpolates_across_tile_edge_with_no_seam() {
        let home = home_tile();
        let ramp = make_grid(home.x - 1, home.x + 1, home.y - 1, home.y + 1, |gx, _| {
            (gx * 10) as f32
        });
        let gx = ((home.x + 1) * i64::from(SIZE) - 1) as f64;
        let gy = (home.y * i64::from(SIZE) + 4) as f64;
        let p = at_fraction(gx + 0.5, gy);
        let s = sample_elevation(&ramp, p.lon, p.lat).expect("valid sample");
        assert_close(s, (gx + 0.5) * 10.0, 4);
    }

    #[test]
    fn reports_hole_instead_of_interpolating_over_missing_tile() {
        let home = home_tile();
        let mut holed = make_grid(home.x - 1, home.x + 1, home.y - 1, home.y + 1, |gx, _| {
            (gx * 10) as f32
        });
        holed.tiles.remove(&tile_key(home.x + 1, home.y));
        let p = at_pixel(
            (home.x + 1) * i64::from(SIZE) + 2,
            home.y * i64::from(SIZE) + 2,
        );
        let err = sample_elevation(&holed, p.lon, p.lat).unwrap_err();
        assert_eq!(err.kind_str(), "data-limitation");
        assert_eq!(
            err.detail(),
            format!("DEM hole: tile {Z}/{}/{} is missing", home.x + 1, home.y)
        );
    }

    #[test]
    fn reports_hole_when_only_bilinear_neighbour_is_missing() {
        let home = home_tile();
        let mut holed = make_grid(home.x - 1, home.x + 1, home.y - 1, home.y + 1, |gx, _| {
            (gx * 10) as f32
        });
        holed.tiles.remove(&tile_key(home.x + 1, home.y));
        let p = at_fraction(
            ((home.x + 1) * i64::from(SIZE)) as f64 - 0.5,
            (home.y * i64::from(SIZE) + 2) as f64,
        );
        assert!(sample_elevation(&holed, p.lon, p.lat).is_err());
    }

    #[test]
    fn exact_edge_pixel_centre_does_not_require_missing_adjacent_tile() {
        let home = home_tile();
        let mut single = BTreeMap::new();
        single.insert(
            tile_key(home.x, home.y),
            DemTile {
                width: SIZE,
                height: SIZE,
                heights: vec![42.0; (SIZE * SIZE) as usize],
            },
        );
        let grid = ElevationGrid {
            zoom: Z,
            tile_size: SIZE,
            tiles: single,
        };
        let p = tile_pixel_to_lon_lat(home, SIZE - 1, SIZE - 1, SIZE);
        let s = sample_elevation(&grid, p.lon, p.lat).expect("zero-weight neighbour skipped");
        assert_close(s, 42.0, 6);
    }

    #[test]
    fn wraps_world_x_across_antimeridian_and_reports_latitude_outside_map() {
        let mut tiles = BTreeMap::new();
        tiles.insert(
            tile_key(0, 0),
            DemTile {
                width: 4,
                height: 4,
                heights: vec![100.0; 16],
            },
        );
        let grid = ElevationGrid {
            zoom: 0,
            tile_size: 4,
            tiles,
        };
        // At lon = -180, gx = -0.5 wraps to pixel 3 and pixel 0 of tile 0/0.
        let wrapped = sample_elevation(&grid, -180.0, 0.0).expect("world-x wrap");
        assert_close(wrapped, 100.0, 6);

        // At lat = +90 (clamped to MAX_MERCATOR_LAT_DEG), gy = -0.5 steps outside gy >= 0.
        let err = sample_elevation(&grid, 0.0, 90.0).unwrap_err();
        assert_eq!(err.kind_str(), "data-limitation");
        assert!(
            err.detail()
                .contains("latitude outside the Web Mercator map")
        );
    }

    #[test]
    fn rejects_tile_whose_size_disagrees_with_grid() {
        let home = home_tile();
        let mut bad = make_grid(home.x - 1, home.x + 1, home.y - 1, home.y + 1, |gx, _| {
            (gx * 10) as f32
        });
        bad.tiles.insert(
            tile_key(home.x, home.y),
            DemTile {
                width: 4,
                height: 4,
                heights: vec![0.0; 16],
            },
        );
        let p = at_pixel(home.x * i64::from(SIZE) + 2, home.y * i64::from(SIZE) + 2);
        let err = sample_elevation(&bad, p.lon, p.lat).unwrap_err();
        assert_eq!(err.kind_str(), "malformed-input");
    }
}
