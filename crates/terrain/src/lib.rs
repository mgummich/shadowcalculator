//! DEM tiles, elevation grid sampling, curvature-aware horizon march, and multi-source fallback.
//!
//! Pure deterministic Rust (`opensun-terrain`): raw DEM RGBA bytes are an input and
//! network/image transport is injected via [`DemTileTransport`].

pub mod dem;
pub mod grid;
pub mod horizon;
pub mod source;
pub mod tile;

pub use dem::{DemEncoding, DemTile, decode_dem_pixel, decode_dem_tile};
pub use grid::{ElevationGrid, sample_elevation, tile_key};
pub use horizon::{
    DEFAULT_MAX_DISTANCE_METRES, DEFAULT_REFRACTION_COEFFICIENT, DEFAULT_STEP_METRES,
    EARTH_RADIUS_M, HorizonMarchOptions, TerrainHorizon, curvature_drop, is_sun_blocked_by_terrain,
    march_terrain_horizon,
};
pub use source::{
    COARSE_TERRAIN_RESOLUTION_THRESHOLD_M, DEFAULT_MAX_TILES, DEFAULT_TIMEOUT_MS, DecodedImage,
    DemBBox, DemSource, DemTileFetchError, DemTileTransport, ElevationGridLoad,
    LoadElevationGridOptions, WEB_MERCATOR_METRES_PER_PIXEL_Z0, build_dem_quality,
    dem_resolution_metres, load_elevation_grid, load_elevation_grid_with_fallback,
    mapbox_terrain_rgb_source, terrarium_source,
};
pub use tile::{
    FracTile, MAX_MERCATOR_LAT_DEG, Tile, lon_lat_to_tile, lon_lat_to_tile_fraction,
    tile_pixel_to_lon_lat, tile_to_lon_lat,
};
