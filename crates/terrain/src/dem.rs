//! DEM tile decoding from raw RGBA bytes.
//!
//! The encoding is never guessed — the two schemes produce plausible-looking but wrong
//! elevations when swapped (a Terrarium tile read as Terrain-RGB is off by kilometres):
//! - [`DemEncoding::Terrarium`] (Mapzen / AWS Terrain Tiles): `h = (R*256 + G + B/256) - 32768`
//! - [`DemEncoding::Mapbox`] (Mapbox Terrain-RGB): `h = -10000 + (R*65536 + G*256 + B)*0.1`

use opensun_data_model::{Failure, OpenSunResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DemEncoding {
    Terrarium,
    Mapbox,
}

/// Decoded elevations in metres, row-major from the north-west pixel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DemTile {
    pub width: u32,
    pub height: u32,
    /// Row-major heights in metres (`heights.len() == (width * height) as usize`).
    pub heights: Vec<f32>,
}

/// Elevation in metres from one RGB triple. Exact inverse of the published encodings.
pub fn decode_dem_pixel(encoding: DemEncoding, r: u8, g: u8, b: u8) -> f64 {
    let r = f64::from(r);
    let g = f64::from(g);
    let b = f64::from(b);
    match encoding {
        DemEncoding::Terrarium => r * 256.0 + g + b / 256.0 - 32_768.0,
        DemEncoding::Mapbox => -10_000.0 + (r * 65_536.0 + g * 256.0 + b) * 0.1,
    }
}

/// Decode a `width * height` RGBA byte slice (4 bytes per pixel, row-major,
/// north-west origin) into elevations in metres. RGB only; alpha is ignored.
pub fn decode_dem_tile(
    encoding: DemEncoding,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> OpenSunResult<DemTile> {
    if width == 0 || height == 0 {
        return Err(Failure::malformed(format!(
            "bad DEM tile size {width}x{height}"
        )));
    }
    let Some(pixel_count) = (width as usize).checked_mul(height as usize) else {
        return Err(Failure::malformed(format!(
            "bad DEM tile size {width}x{height}"
        )));
    };
    let Some(expected_bytes) = pixel_count.checked_mul(4) else {
        return Err(Failure::malformed(format!(
            "bad DEM tile size {width}x{height}"
        )));
    };
    if rgba.len() != expected_bytes {
        return Err(Failure::malformed(format!(
            "DEM tile byte length {} != {expected_bytes} for {width}x{height} RGBA",
            rgba.len()
        )));
    }

    let mut heights = Vec::with_capacity(pixel_count);
    for &[r, g, b, _] in rgba.as_chunks::<4>().0 {
        heights.push(decode_dem_pixel(encoding, r, g, b) as f32);
    }
    Ok(DemTile {
        width,
        height,
        heights,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference encoders written from the published specs (inverse of the decoders).
    fn encode(encoding: DemEncoding, h: f64) -> [u8; 3] {
        let v = match encoding {
            DemEncoding::Terrarium => ((h + 32_768.0) * 256.0).round() as i64,
            DemEncoding::Mapbox => ((h + 10_000.0) / 0.1).round() as i64,
        };
        [
            ((v >> 16) & 255) as u8,
            ((v >> 8) & 255) as u8,
            (v & 255) as u8,
        ]
    }

    fn assert_close(actual: f64, expected: f64, decimals: i32) {
        let tol = 0.5 * 10.0_f64.powi(-decimals);
        assert!(
            (actual - expected).abs() < tol,
            "expected {actual} to be within {tol} of {expected}"
        );
    }

    #[test]
    fn terrarium_hits_documented_minimum_and_maximum() {
        assert_eq!(decode_dem_pixel(DemEncoding::Terrarium, 0, 0, 0), -32_768.0);
        assert_close(
            decode_dem_pixel(DemEncoding::Terrarium, 255, 255, 255),
            32_767.996_093_75,
            10,
        );
    }

    #[test]
    fn mapbox_hits_documented_minimum_and_maximum() {
        assert_eq!(decode_dem_pixel(DemEncoding::Mapbox, 0, 0, 0), -10_000.0);
        assert_close(
            decode_dem_pixel(DemEncoding::Mapbox, 255, 255, 255),
            1_667_721.5,
            6,
        );
    }

    #[test]
    fn round_trips_exactly_including_negative_elevations() {
        let heights = [-400.0, -100.5, -1.0, 0.0, 0.5, 42.0, 2962.0, 8848.5];
        for encoding in [DemEncoding::Terrarium, DemEncoding::Mapbox] {
            for h in heights {
                let [r, g, b] = encode(encoding, h);
                assert_close(decode_dem_pixel(encoding, r, g, b), h, 6);
            }
        }
    }

    #[test]
    fn encodings_disagree_wildly_so_caller_must_pick_one() {
        let [r, g, b] = encode(DemEncoding::Terrarium, 1000.0);
        assert!((decode_dem_pixel(DemEncoding::Mapbox, r, g, b) - 1000.0).abs() > 1000.0);
    }

    #[test]
    fn decodes_whole_rgba_tile_row_major_and_ignores_alpha() {
        let w = 3;
        let h = 2;
        let heights: [f32; 6] = [-100.0, 0.0, 250.5, 1000.0, -32.25, 8848.0];
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for (i, &v) in heights.iter().enumerate() {
            let [r, g, b] = encode(DemEncoding::Terrarium, f64::from(v));
            rgba[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, 7]);
        }
        let tile = decode_dem_tile(DemEncoding::Terrarium, &rgba, w, h).expect("valid tile");
        assert_eq!(tile.width, 3);
        assert_eq!(tile.height, 2);
        assert_eq!(tile.heights, heights);
    }

    #[test]
    fn rejects_byte_array_not_matching_stated_size() {
        let err = decode_dem_tile(DemEncoding::Mapbox, &[0_u8; 10], 2, 2).unwrap_err();
        assert_eq!(err.kind_str(), "malformed-input");
    }

    #[test]
    fn rejects_empty_size() {
        assert!(decode_dem_tile(DemEncoding::Mapbox, &[], 0, 0).is_err());
        assert!(decode_dem_tile(DemEncoding::Mapbox, &[0_u8; 8], 2, 0).is_err());
        assert!(decode_dem_tile(DemEncoding::Mapbox, &[0_u8; 8], 0, 2).is_err());
    }
}
