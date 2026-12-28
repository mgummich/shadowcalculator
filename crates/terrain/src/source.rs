//! DEM sources, resolution/quality provenance, and async tile grid loading with deterministic fallback.

use crate::dem::{DemEncoding, DemTile, decode_dem_tile};
use crate::grid::{ElevationGrid, tile_key};
use crate::tile::lon_lat_to_tile;
use opensun_data_model::{
    DataQualityIssue, DataQualityLevel, DataQualityResult, DataSourceRef, Failure, OpenSunResult,
    TerrainModel, TerrainRef, data_quality,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::Poll;

const PROVIDER: &str = "dem-tiles";

/// Default per-tile fetch timeout in milliseconds.
pub const DEFAULT_TIMEOUT_MS: u64 = 15_000;

/// Default maximum tile count per [`load_elevation_grid`] request.
pub const DEFAULT_MAX_TILES: usize = 16;

/// Web Mercator scale constant: metres per pixel at zoom 0, equator, 256px tiles.
pub const WEB_MERCATOR_METRES_PER_PIXEL_Z0: f64 = 156_543.033_92;

/// Above this ground resolution (metres/pixel), a DEM is flagged with [`DataQualityIssue::CoarseTerrain`].
pub const COARSE_TERRAIN_RESOLUTION_THRESHOLD_M: f64 = 30.0;

/// Geographic bounding box in WGS84 degrees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DemBBox {
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DemSource {
    /// Stable machine id, e.g. `"terrarium"`. Used as `TerrainRef.provider`.
    pub id: String,
    /// Attribution/provenance string for the UI, e.g. `"AWS Terrain Tiles (Mapzen/Terrarium)"`.
    pub label: String,
    pub encoding: DemEncoding,
    pub tile_size: u32,
    pub max_zoom: u32,
    /// `{z}/{x}/{y}` template.
    pub url_template: String,
    pub attribution_url: String,
    /// DTM (bare earth) vs DSM (surface, includes buildings/canopy) vs unknown.
    pub model: TerrainModel,
    /// Stable dataset id, e.g. `"aws-terrarium"`. Used as `TerrainRef.dataset_id`.
    pub dataset_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertical_datum: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub quality: DataQualityLevel,
}

/// AWS Terrain Tiles (Mapzen/Terrarium) global mosaic.
/// `model` is [`TerrainModel::Unknown`] because SRTM/EU-DEM reflective-surface tiles are blended
/// with lidar bare-earth tiles without per-pixel provenance.
pub fn terrarium_source() -> DemSource {
    DemSource {
        id: "terrarium".to_owned(),
        label: "AWS Terrain Tiles (Mapzen/Terrarium)".to_owned(),
        encoding: DemEncoding::Terrarium,
        tile_size: 256,
        max_zoom: 15,
        url_template: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png"
            .to_owned(),
        attribution_url: "https://github.com/tilezen/joerd/blob/master/docs/attribution.md"
            .to_owned(),
        model: TerrainModel::Unknown,
        dataset_id: "aws-terrarium".to_owned(),
        vertical_datum: None,
        version: None,
        quality: DataQualityLevel::Derived,
    }
}

/// Mapbox Terrain-RGB v1 global mosaic.
/// `model` is [`TerrainModel::Unknown`] for the same mixed bare-earth/reflective-surface reason as [`terrarium_source`].
pub fn mapbox_terrain_rgb_source() -> DemSource {
    DemSource {
        id: "mapbox-terrain-rgb".to_owned(),
        label: "Mapbox Terrain-RGB".to_owned(),
        encoding: DemEncoding::Mapbox,
        tile_size: 256,
        max_zoom: 15,
        url_template:
            "https://api.mapbox.com/v4/mapbox.terrain-rgb/{z}/{x}/{y}.pngraw?access_token={MAPBOX_ACCESS_TOKEN}"
                .to_owned(),
        attribution_url:
            "https://docs.mapbox.com/data/tilesets/reference/mapbox-terrain-rgb-v1/".to_owned(),
        model: TerrainModel::Unknown,
        dataset_id: "mapbox-terrain-rgb-v1".to_owned(),
        vertical_datum: None,
        version: None,
        quality: DataQualityLevel::Derived,
    }
}

/// Actual ground resolution (metres/pixel) of a DEM tile at a given zoom and latitude.
pub fn dem_resolution_metres(source: &DemSource, zoom: u32, latitude_degrees: f64) -> f64 {
    let metres_per_pixel_at_256 = (WEB_MERCATOR_METRES_PER_PIXEL_Z0
        * ((latitude_degrees * PI) / 180.0).cos())
        / 2.0_f64.powi(zoom as i32);
    metres_per_pixel_at_256 * (256.0 / f64::from(source.tile_size))
}

/// Builds the [`DataQualityResult`] for one DEM load.
/// Partial coverage and DSM / unknown surface double-counting caveats are recorded as assumptions.
pub fn build_dem_quality(
    source: &DemSource,
    resolution_metres: f64,
    requested_tiles: usize,
    loaded_tiles: usize,
) -> DataQualityResult {
    let source_ref = DataSourceRef {
        provider: source.id.clone(),
        source_id: None,
        dataset: Some(source.dataset_id.clone()),
        version: source.version.clone(),
    };
    let mut issues = Vec::new();
    let mut assumptions = Vec::new();

    let is_coarse = resolution_metres > COARSE_TERRAIN_RESOLUTION_THRESHOLD_M;
    let is_partial = loaded_tiles < requested_tiles;
    if is_coarse || is_partial {
        issues.push(DataQualityIssue::CoarseTerrain);
    }
    if is_partial {
        assumptions.push(format!(
            "partial DEM coverage: {loaded_tiles} of {requested_tiles} requested tile(s) loaded; the rest are holes, not interpolated"
        ));
    }
    if source.model == TerrainModel::Dsm {
        assumptions.push(
            "terrain source is a DSM (surface model): elevations already include buildings and vegetation. Combining this with separately-modelled building/vegetation obstacles double-counts them."
                .to_owned(),
        );
    }
    if source.model == TerrainModel::Unknown {
        assumptions.push(
            "terrain source does not state whether it measures bare earth (DTM) or the reflective surface (DSM); it may already include canopy and rooftops in places, which would double-count them against separately-modelled obstacles."
                .to_owned(),
        );
    }

    data_quality(source.quality, source_ref, issues, assumptions)
}

/// Decoded RGBA image pixels for one DEM raster tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Transport/decode error returned by a [`DemTileTransport`] implementation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemTileFetchError {
    Timeout,
    Http { status: u16, excerpt: String },
    Transport(String),
    Decode(String),
}

/// Injected async tile fetcher and image decoder (e.g. `fetch` + `OffscreenCanvas` in WASM, or stubs in tests).
#[allow(async_fn_in_trait)]
pub trait DemTileTransport {
    async fn fetch_and_decode(
        &self,
        url: &str,
        timeout_ms: u64,
    ) -> Result<DecodedImage, DemTileFetchError>;
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

fn default_max_tiles() -> usize {
    DEFAULT_MAX_TILES
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadElevationGridOptions {
    pub bbox: DemBBox,
    pub zoom: u32,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_max_tiles")]
    pub max_tiles: usize,
}

impl LoadElevationGridOptions {
    pub fn new(bbox: DemBBox, zoom: u32) -> Self {
        Self {
            bbox,
            zoom,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            max_tiles: DEFAULT_MAX_TILES,
        }
    }
}

impl Default for LoadElevationGridOptions {
    fn default() -> Self {
        Self {
            bbox: DemBBox {
                south: 0.0,
                west: 0.0,
                north: 0.0,
                east: 0.0,
            },
            zoom: 0,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            max_tiles: DEFAULT_MAX_TILES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElevationGridLoad {
    pub grid: ElevationGrid,
    pub source: DemSource,
    pub requested_tiles: usize,
    pub loaded_tiles: usize,
    /// One entry per tile that failed; the grid still covers the tiles that succeeded.
    pub failures: Vec<Failure>,
    /// Resolved provenance: provider, dataset, actual resolution, model, datum, version, quality.
    pub terrain_ref: TerrainRef,
    /// Level, issues, sources, and assumptions for this load.
    pub quality: DataQualityResult,
}

fn validate_request(source: &DemSource, options: &LoadElevationGridOptions) -> Option<String> {
    let bbox = &options.bbox;
    for (k, v) in [
        ("south", bbox.south),
        ("west", bbox.west),
        ("north", bbox.north),
        ("east", bbox.east),
    ] {
        if !v.is_finite() {
            return Some(format!("bbox.{k} is not finite"));
        }
    }
    if bbox.south < -90.0 || bbox.north > 90.0 || bbox.south >= bbox.north {
        return Some("bbox latitudes out of order or range".to_owned());
    }
    if bbox.west < -180.0 || bbox.east > 180.0 || bbox.west >= bbox.east {
        return Some("bbox longitudes out of order or range".to_owned());
    }
    if options.zoom > source.max_zoom {
        return Some(format!(
            "zoom {} must be an integer in 0..{}",
            options.zoom, source.max_zoom
        ));
    }
    if source.tile_size == 0 {
        return Some("source.tileSize must be > 0".to_owned());
    }
    None
}

fn tile_url(source: &DemSource, z: u32, x: i64, y: i64) -> String {
    source
        .url_template
        .replacen("{z}", &z.to_string(), 1)
        .replacen("{x}", &x.to_string(), 1)
        .replacen("{y}", &y.to_string(), 1)
}

async fn fetch_one_tile<T: DemTileTransport + ?Sized>(
    source: &DemSource,
    transport: &T,
    timeout_ms: u64,
    z: u32,
    x: i64,
    y: i64,
    url: &str,
) -> OpenSunResult<(i64, i64, DemTile)> {
    let pixels = match transport.fetch_and_decode(url, timeout_ms).await {
        Ok(img) => img,
        Err(DemTileFetchError::Timeout) => {
            return Err(Failure::provider_unavailable(
                PROVIDER,
                format!("DEM tile {z}/{x}/{y} timed out after {timeout_ms} ms"),
            ));
        }
        Err(DemTileFetchError::Transport(cause)) => {
            return Err(Failure::provider_unavailable(
                PROVIDER,
                format!("DEM tile {z}/{x}/{y} request failed: {cause}"),
            ));
        }
        Err(DemTileFetchError::Http { status, excerpt }) => {
            let clipped: String = excerpt.trim().chars().take(200).collect();
            let detail = if clipped.is_empty() {
                format!("DEM tile {z}/{x}/{y} returned HTTP {status}")
            } else {
                format!("DEM tile {z}/{x}/{y} returned HTTP {status}: {clipped}")
            };
            return Err(Failure::provider_unavailable(PROVIDER, detail));
        }
        Err(DemTileFetchError::Decode(cause)) => {
            return Err(Failure::provider_unavailable(
                PROVIDER,
                format!("DEM tile {z}/{x}/{y} image decode failed: {cause}"),
            ));
        }
    };

    let tile = decode_dem_tile(source.encoding, &pixels.rgba, pixels.width, pixels.height)?;
    Ok((x, y, tile))
}

async fn join_all<F>(futures: Vec<F>) -> Vec<F::Output>
where
    F: Future,
{
    let mut pending: Vec<Option<Pin<Box<F>>>> =
        futures.into_iter().map(|f| Some(Box::pin(f))).collect();
    let mut outputs: Vec<Option<F::Output>> = (0..pending.len()).map(|_| None).collect();
    poll_fn(|cx| {
        let mut all_done = true;
        for (i, slot) in pending.iter_mut().enumerate() {
            if let Some(fut) = slot {
                match fut.as_mut().poll(cx) {
                    Poll::Ready(val) => {
                        outputs[i] = Some(val);
                        *slot = None;
                    }
                    Poll::Pending => {
                        all_done = false;
                    }
                }
            }
        }
        if all_done {
            Poll::Ready(
                outputs
                    .iter_mut()
                    .map(|o| o.take().expect("completed future output"))
                    .collect(),
            )
        } else {
            Poll::Pending
        }
    })
    .await
}

/// Turns a WGS84 bbox at one zoom into an [`ElevationGrid`], fetching and decoding each covering tile.
pub async fn load_elevation_grid<T: DemTileTransport + ?Sized>(
    source: &DemSource,
    options: &LoadElevationGridOptions,
    transport: &T,
) -> OpenSunResult<ElevationGridLoad> {
    if let Some(validation_error) = validate_request(source, options) {
        return Err(Failure::malformed(validation_error));
    }

    let bbox = &options.bbox;
    let zoom = options.zoom;
    let nw = lon_lat_to_tile(bbox.west, bbox.north, zoom);
    let se = lon_lat_to_tile(bbox.east, bbox.south, zoom);
    let x_min = nw.x.min(se.x);
    let x_max = nw.x.max(se.x);
    let y_min = nw.y.min(se.y);
    let y_max = nw.y.max(se.y);

    let x_count = (x_max - x_min + 1) as u128;
    let y_count = (y_max - y_min + 1) as u128;
    let total_tiles = x_count * y_count;
    if total_tiles > options.max_tiles as u128 {
        return Err(Failure::malformed(format!(
            "DEM request would fetch {total_tiles} tiles, exceeding maxTiles {}",
            options.max_tiles
        )));
    }

    let mut requests = Vec::with_capacity(total_tiles as usize);
    for x in x_min..=x_max {
        for y in y_min..=y_max {
            requests.push((x, y, tile_url(source, zoom, x, y)));
        }
    }

    let tile_futures: Vec<_> = requests
        .iter()
        .map(|(x, y, url)| {
            fetch_one_tile(
                source,
                transport,
                options.timeout_ms,
                zoom,
                *x,
                *y,
                url.as_str(),
            )
        })
        .collect();
    let results = join_all(tile_futures).await;

    let mut tiles = BTreeMap::new();
    let mut failures = Vec::new();
    for result in results {
        match result {
            Ok((x, y, tile)) => {
                tiles.insert(tile_key(x, y), tile);
            }
            Err(failure) => failures.push(failure),
        }
    }
    failures.sort_by(|a, b| a.detail().cmp(b.detail()));

    let requested_tiles = requests.len();
    if tiles.is_empty() {
        return Err(Failure::provider_unavailable(
            PROVIDER,
            format!("all {requested_tiles} DEM tile(s) failed to load"),
        ));
    }

    let loaded_tiles = tiles.len();
    let grid = ElevationGrid {
        zoom,
        tile_size: source.tile_size,
        tiles,
    };
    // Actual resolution evaluated at the bbox's centre latitude.
    let centre_latitude = (bbox.south + bbox.north) / 2.0;
    let resolution_metres = dem_resolution_metres(source, zoom, centre_latitude);
    let quality = build_dem_quality(source, resolution_metres, requested_tiles, loaded_tiles);
    let terrain_ref = TerrainRef {
        provider: source.id.clone(),
        dataset_id: source.dataset_id.clone(),
        resolution_metres,
        model: source.model,
        vertical_datum: source.vertical_datum.clone(),
        version: source.version.clone(),
        quality: Some(quality.clone()),
    };

    Ok(ElevationGridLoad {
        grid,
        source: source.clone(),
        requested_tiles,
        loaded_tiles,
        failures,
        terrain_ref,
        quality,
    })
}

/// Tries `sources` in slice order, returning the first one that loads a usable grid.
/// Deterministic: no scoring, no racing. Records failed sources in `quality.assumptions`.
pub async fn load_elevation_grid_with_fallback<T: DemTileTransport + ?Sized>(
    sources: &[DemSource],
    options: &LoadElevationGridOptions,
    transport: &T,
) -> OpenSunResult<ElevationGridLoad> {
    if sources.is_empty() {
        return Err(Failure::malformed(
            "loadElevationGridWithFallback requires at least one source",
        ));
    }

    let mut failed_sources: Vec<String> = Vec::new();
    for source in sources {
        match load_elevation_grid(source, options, transport).await {
            Ok(mut load) => {
                if failed_sources.is_empty() {
                    return Ok(load);
                }
                load.quality.assumptions.push(format!(
                    "fallback: used \"{}\" after {} failed",
                    source.label,
                    failed_sources.join(", ")
                ));
                load.terrain_ref.quality = Some(load.quality.clone());
                return Ok(load);
            }
            Err(failure) => {
                failed_sources.push(format!("\"{}\" ({})", source.label, failure.detail()));
            }
        }
    }

    Err(Failure::provider_unavailable(
        PROVIDER,
        format!(
            "all {} DEM source(s) failed: {}",
            sources.len(),
            failed_sources.join("; ")
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::sample_elevation;
    use crate::tile::{Tile, tile_pixel_to_lon_lat, tile_to_lon_lat};
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::task::{Context, Waker};

    fn block_on<F: Future>(fut: F) -> F::Output {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut fut = std::pin::pin!(fut);
        // Bounded loop supports both immediately-ready and multi-poll test futures.
        for _ in 0..64 {
            if let Poll::Ready(val) = fut.as_mut().poll(&mut cx) {
                return val;
            }
        }
        panic!("test future did not resolve within 64 polls");
    }

    const TILE_SIZE: u32 = 4;
    const Z: u32 = 5;

    fn test_source() -> DemSource {
        DemSource {
            id: "test-fixture".to_owned(),
            label: "test fixture".to_owned(),
            encoding: DemEncoding::Terrarium,
            tile_size: TILE_SIZE,
            max_zoom: 10,
            url_template: "https://example.com/dem/{z}/{x}/{y}.png".to_owned(),
            attribution_url: "https://example.com/attribution".to_owned(),
            model: TerrainModel::Dtm,
            dataset_id: "test-fixture-dtm".to_owned(),
            vertical_datum: None,
            version: None,
            quality: DataQualityLevel::Authoritative,
        }
    }

    fn unavailable_source() -> DemSource {
        DemSource {
            id: "unavailable-fixture".to_owned(),
            label: "unavailable fixture".to_owned(),
            ..test_source()
        }
    }

    fn dsm_test_source() -> DemSource {
        DemSource {
            id: "dsm-fixture".to_owned(),
            label: "dsm fixture".to_owned(),
            model: TerrainModel::Dsm,
            dataset_id: "test-fixture-dsm".to_owned(),
            quality: DataQualityLevel::Derived,
            ..test_source()
        }
    }

    fn fine_source() -> DemSource {
        DemSource {
            id: "fine-fixture".to_owned(),
            tile_size: 256,
            max_zoom: 20,
            ..test_source()
        }
    }

    fn expected_elevation(x: i64, y: i64) -> f64 {
        ((x & 0xff) as f64) * 256.0 + ((y & 0xff) as f64) - 32_768.0
    }

    fn parse_zxy_from_url(url: &str) -> Option<(u32, i64, i64)> {
        let stripped = url.strip_suffix(".png")?;
        let mut parts = stripped.rsplit('/');
        let y: i64 = parts.next()?.parse().ok()?;
        let x: i64 = parts.next()?.parse().ok()?;
        let z: u32 = parts.next()?.parse().ok()?;
        Some((z, x, y))
    }

    fn uniform_image(size: u32, x: i64, y: i64) -> DecodedImage {
        let mut rgba = vec![0_u8; (size * size * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [(x & 0xff) as u8, (y & 0xff) as u8, 0, 255];
        }
        DecodedImage {
            width: size,
            height: size,
            rgba,
        }
    }

    #[derive(Default)]
    struct StubTransport {
        tile_size: u32,
        fail_404: BTreeSet<String>,
        fail_500: BTreeSet<String>,
        throw_for: BTreeSet<String>,
        timeout_for: BTreeSet<String>,
        decode_fail_for: BTreeSet<String>,
        fail_host: Option<String>,
        always_fail: bool,
        yield_once: Cell<bool>,
    }

    impl StubTransport {
        fn new(tile_size: u32) -> Self {
            Self {
                tile_size,
                ..Self::default()
            }
        }
    }

    impl DemTileTransport for StubTransport {
        async fn fetch_and_decode(
            &self,
            url: &str,
            _timeout_ms: u64,
        ) -> Result<DecodedImage, DemTileFetchError> {
            if self.yield_once.replace(false) {
                let mut yielded = false;
                poll_fn(|_| {
                    if yielded {
                        Poll::Ready(())
                    } else {
                        yielded = true;
                        Poll::Pending
                    }
                })
                .await;
            }
            if let Some(host) = &self.fail_host
                && url.contains(host.as_str())
            {
                return Err(DemTileFetchError::Http {
                    status: 500,
                    excerpt: "down".to_owned(),
                });
            }
            let (z, x, y) =
                parse_zxy_from_url(url).unwrap_or_else(|| panic!("unexpected url {url}"));
            let key = format!("{z}/{x}/{y}");
            if self.timeout_for.contains(&key) {
                return Err(DemTileFetchError::Timeout);
            }
            if self.throw_for.contains(&key) {
                return Err(DemTileFetchError::Transport(
                    "simulated network failure".to_owned(),
                ));
            }
            if self.decode_fail_for.contains(&key) {
                return Err(DemTileFetchError::Decode("corrupt PNG".to_owned()));
            }
            if self.always_fail || self.fail_500.contains(&key) {
                return Err(DemTileFetchError::Http {
                    status: 500,
                    excerpt: "internal error".to_owned(),
                });
            }
            if self.fail_404.contains(&key) {
                return Err(DemTileFetchError::Http {
                    status: 404,
                    excerpt: "tile not found".to_owned(),
                });
            }
            Ok(uniform_image(self.tile_size, x, y))
        }
    }

    struct NeverTransport;

    impl DemTileTransport for NeverTransport {
        async fn fetch_and_decode(
            &self,
            _url: &str,
            _timeout_ms: u64,
        ) -> Result<DecodedImage, DemTileFetchError> {
            panic!("validation should short-circuit before transport");
        }
    }

    /// Bbox covering exactly tiles `[x0..=x1] x [y0..=y1]` at zoom `z`.
    fn bbox_for_tiles(z: u32, x0: i64, y0: i64, x1: i64, y1: i64, tile_size: u32) -> DemBBox {
        let nw = tile_to_lon_lat(Tile { z, x: x0, y: y0 });
        let se = tile_pixel_to_lon_lat(
            Tile { z, x: x1, y: y1 },
            tile_size - 1,
            tile_size - 1,
            tile_size,
        );
        DemBBox {
            south: se.lat,
            west: nw.lon,
            north: nw.lat,
            east: se.lon,
        }
    }

    fn assert_close(actual: f64, expected: f64, decimals: i32) {
        let tol = 0.5 * 10.0_f64.powi(-decimals);
        assert!(
            (actual - expected).abs() < tol,
            "expected {actual} to be within {tol} of {expected}"
        );
    }

    #[test]
    fn happy_path_sample_elevation_matches_hand_computed_value() {
        let bbox = bbox_for_tiles(Z, 10, 10, 10, 10, TILE_SIZE);
        let transport = StubTransport {
            yield_once: Cell::new(true),
            ..StubTransport::new(TILE_SIZE)
        };
        let load = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &transport,
        ))
        .expect("grid loaded");
        assert_eq!(load.requested_tiles, 1);
        assert_eq!(load.loaded_tiles, 1);
        assert!(load.failures.is_empty());

        let centre = tile_pixel_to_lon_lat(Tile { z: Z, x: 10, y: 10 }, 2, 2, TILE_SIZE);
        let sample = sample_elevation(&load.grid, centre.lon, centre.lat).expect("valid sample");
        assert_close(sample, expected_elevation(10, 10), 6);
    }

    #[test]
    fn requests_four_tiles_for_2x2_bbox_keyed_by_tile_key() {
        let bbox = bbox_for_tiles(Z, 10, 10, 11, 11, TILE_SIZE);
        let load = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &StubTransport::new(TILE_SIZE),
        ))
        .expect("grid loaded");
        assert_eq!(load.requested_tiles, 4);
        assert_eq!(load.loaded_tiles, 4);
        let keys: Vec<String> = load.grid.tiles.keys().cloned().collect();
        let mut expected = vec![
            tile_key(10, 10),
            tile_key(10, 11),
            tile_key(11, 10),
            tile_key(11, 11),
        ];
        expected.sort();
        assert_eq!(keys, expected);
    }

    #[test]
    fn one_tile_404s_reports_failure_keeps_rest_and_holes_missing_tile() {
        let bbox = bbox_for_tiles(Z, 10, 10, 11, 11, TILE_SIZE);
        let mut transport = StubTransport::new(TILE_SIZE);
        transport.fail_404.insert(format!("{Z}/11/11"));
        let load = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &transport,
        ))
        .expect("partial grid loaded");
        assert_eq!(load.requested_tiles, 4);
        assert_eq!(load.loaded_tiles, 3);
        assert_eq!(load.failures.len(), 1);
        assert_eq!(load.failures[0].kind_str(), "provider-unavailable");

        let ok_centre = tile_pixel_to_lon_lat(Tile { z: Z, x: 10, y: 10 }, 2, 2, TILE_SIZE);
        let ok_sample =
            sample_elevation(&load.grid, ok_centre.lon, ok_centre.lat).expect("present tile");
        assert_close(ok_sample, expected_elevation(10, 10), 6);

        let hole_centre = tile_pixel_to_lon_lat(Tile { z: Z, x: 11, y: 11 }, 2, 2, TILE_SIZE);
        let hole_err = sample_elevation(&load.grid, hole_centre.lon, hole_centre.lat).unwrap_err();
        assert_eq!(hole_err.kind_str(), "data-limitation");
    }

    #[test]
    fn returns_provider_unavailable_when_every_tile_fails() {
        let bbox = bbox_for_tiles(Z, 10, 10, 11, 11, TILE_SIZE);
        let transport = StubTransport {
            always_fail: true,
            ..StubTransport::new(TILE_SIZE)
        };
        let err = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &transport,
        ))
        .unwrap_err();
        assert_eq!(err.kind_str(), "provider-unavailable");
    }

    #[test]
    fn rejects_malformed_bboxes_and_zooms_without_fetching() {
        let base = bbox_for_tiles(Z, 10, 10, 10, 10, TILE_SIZE);
        let src = test_source();
        let cases = [
            LoadElevationGridOptions::new(
                DemBBox {
                    south: base.north,
                    north: base.south,
                    ..base
                },
                Z,
            ),
            LoadElevationGridOptions::new(
                DemBBox {
                    west: f64::NAN,
                    ..base
                },
                Z,
            ),
            LoadElevationGridOptions::new(
                DemBBox {
                    south: -95.0,
                    ..base
                },
                Z,
            ),
            LoadElevationGridOptions::new(
                DemBBox {
                    east: 185.0,
                    ..base
                },
                Z,
            ),
            LoadElevationGridOptions::new(base, src.max_zoom + 1),
        ];
        for opts in &cases {
            let err = block_on(load_elevation_grid(&src, opts, &NeverTransport)).unwrap_err();
            assert_eq!(err.kind_str(), "malformed-input");
        }
    }

    #[test]
    fn refuses_to_exceed_max_tiles_rather_than_silently_truncating() {
        let bbox = bbox_for_tiles(Z, 10, 10, 14, 14, TILE_SIZE); // 5x5 = 25 tiles
        let err = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &NeverTransport,
        ))
        .unwrap_err();
        assert_eq!(err.kind_str(), "malformed-input");
        assert!(err.detail().contains("25"));
    }

    #[test]
    fn classifies_network_timeout_decode_and_http_500_failures() {
        let bbox = bbox_for_tiles(Z, 10, 10, 10, 10, TILE_SIZE);
        let key = format!("{Z}/10/10");

        let mut net = StubTransport::new(TILE_SIZE);
        net.throw_for.insert(key.clone());
        let err = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &net,
        ))
        .unwrap_err();
        assert_eq!(err.kind_str(), "provider-unavailable");

        let mut http = StubTransport::new(TILE_SIZE);
        http.fail_500.insert(key.clone());
        let err = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &http,
        ))
        .unwrap_err();
        assert_eq!(err.kind_str(), "provider-unavailable");

        let mut timeout = StubTransport::new(TILE_SIZE);
        timeout.timeout_for.insert(key.clone());
        let err = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &timeout,
        ))
        .unwrap_err();
        assert_eq!(err.kind_str(), "provider-unavailable");

        let mut dec = StubTransport::new(TILE_SIZE);
        dec.decode_fail_for.insert(key);
        let err = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &dec,
        ))
        .unwrap_err();
        assert_eq!(err.kind_str(), "provider-unavailable");
    }

    #[test]
    fn full_coverage_carries_resolved_provenance_and_no_coarse_issue() {
        let fine = fine_source();
        let fine_zoom = 14;
        let bbox = bbox_for_tiles(fine_zoom, 8000, 8000, 8000, 8000, fine.tile_size);
        let load = block_on(load_elevation_grid(
            &fine,
            &LoadElevationGridOptions::new(bbox, fine_zoom),
            &StubTransport::new(fine.tile_size),
        ))
        .expect("fine grid loaded");

        assert_eq!(load.terrain_ref.provider, fine.id);
        assert_eq!(load.terrain_ref.dataset_id, fine.dataset_id);
        assert_eq!(load.terrain_ref.model, TerrainModel::Dtm);
        assert_close(
            load.terrain_ref.resolution_metres,
            dem_resolution_metres(&fine, fine_zoom, (bbox.south + bbox.north) / 2.0),
            10,
        );
        assert!(load.terrain_ref.resolution_metres < 30.0);
        assert_eq!(load.quality.level, fine.quality);
        assert!(
            !load
                .quality
                .issues
                .contains(&DataQualityIssue::CoarseTerrain)
        );
        assert_eq!(load.terrain_ref.quality.as_ref(), Some(&load.quality));
    }

    #[test]
    fn partial_coverage_records_coarse_terrain_and_loaded_requested_counts() {
        let bbox = bbox_for_tiles(Z, 10, 10, 11, 11, TILE_SIZE);
        let mut transport = StubTransport::new(TILE_SIZE);
        transport.fail_404.insert(format!("{Z}/11/11"));
        let load = block_on(load_elevation_grid(
            &test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &transport,
        ))
        .expect("partial grid");
        assert!(
            load.quality
                .issues
                .contains(&DataQualityIssue::CoarseTerrain)
        );
        assert!(
            load.quality
                .assumptions
                .iter()
                .any(|a| a.contains("3 of 4"))
        );
    }

    #[test]
    fn dsm_source_carries_double_counting_warning_assumption() {
        let bbox = bbox_for_tiles(Z, 10, 10, 10, 10, TILE_SIZE);
        let load = block_on(load_elevation_grid(
            &dsm_test_source(),
            &LoadElevationGridOptions::new(bbox, Z),
            &StubTransport::new(TILE_SIZE),
        ))
        .expect("dsm grid");
        assert_eq!(load.terrain_ref.model, TerrainModel::Dsm);
        assert!(
            load.quality
                .assumptions
                .iter()
                .any(|a| a.to_lowercase().contains("double-count"))
        );
    }

    #[test]
    fn fallback_falls_through_to_next_source_recording_failed_source() {
        let bbox = bbox_for_tiles(Z, 10, 10, 10, 10, TILE_SIZE);
        let first_source = DemSource {
            url_template: "https://unavailable.example.com/dem/{z}/{x}/{y}.png".to_owned(),
            ..unavailable_source()
        };
        let second_source = test_source();
        let transport = StubTransport {
            fail_host: Some("unavailable.example.com".to_owned()),
            ..StubTransport::new(TILE_SIZE)
        };
        let load = block_on(load_elevation_grid_with_fallback(
            &[first_source.clone(), second_source.clone()],
            &LoadElevationGridOptions::new(bbox, Z),
            &transport,
        ))
        .expect("fallback succeeded");
        assert_eq!(load.terrain_ref.provider, second_source.id);
        let expected_assumption = format!(
            "fallback: used \"{}\" after \"{}\" (all 1 DEM tile(s) failed to load) failed",
            second_source.label, first_source.label
        );
        assert!(load.quality.assumptions.contains(&expected_assumption));
        assert_eq!(load.terrain_ref.quality.as_ref(), Some(&load.quality));
    }

    #[test]
    fn fallback_returns_single_clear_failure_when_every_source_fails_or_empty() {
        let bbox = bbox_for_tiles(Z, 10, 10, 10, 10, TILE_SIZE);
        let empty_err = block_on(load_elevation_grid_with_fallback(
            &[],
            &LoadElevationGridOptions::new(bbox, Z),
            &NeverTransport,
        ))
        .unwrap_err();
        assert_eq!(empty_err.kind_str(), "malformed-input");

        let s1 = test_source();
        let s2 = unavailable_source();
        let transport = StubTransport {
            always_fail: true,
            ..StubTransport::new(TILE_SIZE)
        };
        let err = block_on(load_elevation_grid_with_fallback(
            &[s1.clone(), s2.clone()],
            &LoadElevationGridOptions::new(bbox, Z),
            &transport,
        ))
        .unwrap_err();
        assert_eq!(err.kind_str(), "provider-unavailable");
        assert!(err.detail().contains(&s1.label));
        assert!(err.detail().contains(&s2.label));
    }

    #[test]
    fn dem_resolution_metres_matches_hand_computed_value_and_scales_inversely_with_tile_size() {
        let source_256 = DemSource {
            tile_size: 256,
            ..test_source()
        };
        let res = dem_resolution_metres(&source_256, 14, 48.14);
        assert_close(res, 6.375_926, 6);
        assert!(res > 6.3);
        assert!(res < 6.5);

        let source_512 = DemSource {
            tile_size: 512,
            ..test_source()
        };
        assert_close(
            dem_resolution_metres(&source_512, 10, 0.0),
            dem_resolution_metres(&source_256, 10, 0.0) / 2.0,
            10,
        );
    }

    #[test]
    fn shipped_dem_sources_do_not_claim_bare_earth_and_warn_about_unknown_surface_model() {
        assert_eq!(terrarium_source().model, TerrainModel::Unknown);
        assert_eq!(mapbox_terrain_rgb_source().model, TerrainModel::Unknown);
        assert_eq!(terrarium_source().quality, DataQualityLevel::Derived);
        assert_eq!(
            mapbox_terrain_rgb_source().quality,
            DataQualityLevel::Derived
        );

        let unknown_source = DemSource {
            id: "unknown-model-fixture".to_owned(),
            model: TerrainModel::Unknown,
            dataset_id: "test-fixture-unknown".to_owned(),
            ..fine_source()
        };
        let bbox = bbox_for_tiles(Z, 10, 12, 10, 12, unknown_source.tile_size);
        let load = block_on(load_elevation_grid(
            &unknown_source,
            &LoadElevationGridOptions::new(bbox, Z),
            &StubTransport::new(unknown_source.tile_size),
        ))
        .expect("unknown model grid loaded");
        assert_eq!(load.terrain_ref.model, TerrainModel::Unknown);
        assert!(
            load.quality
                .assumptions
                .iter()
                .any(|a| a.contains("double-count"))
        );
    }
}
