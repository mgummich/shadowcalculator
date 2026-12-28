//! Curated public Rust façade for the OpenSun 3D solar, shadow, irradiance, and conflation workspace.
//!
//! Units across all engine APIs are metres, radians, and UTC epoch milliseconds; WGS84 degrees are
//! used only at geographic coordinate boundaries.
//!
//! # Quick Example
//!
//! ```
//! use opensun::data_model::{Scene, SceneOrigin};
//! use opensun::shadow_cpu::{Observer, When, point_sun_visibility, sky_view_factor};
//!
//! let origin = SceneOrigin { lon: 11.5756, lat: 48.1372 };
//! let scene = Scene { origin, buildings: vec![], vegetation: vec![], terrain: None };
//! let observer = Observer::ground(origin.lon, origin.lat, 1.6);
//!
//! let vis = point_sun_visibility(&scene, &observer, When::Timestamp(1_782_040_800_000.0), None)?;
//! let svf = sky_view_factor(&scene, &observer, None, None, None)?;
//! assert!(vis.sunny);
//! assert!((svf.svf_horizontal - 1.0).abs() < 1e-12);
//! # Ok::<(), opensun::data_model::Failure>(())
//! ```

pub use opensun_analysis as analysis;
pub use opensun_data_model as data_model;
pub use opensun_geometry as geometry;
pub use opensun_shadow_cpu as shadow_cpu;
pub use opensun_shadow_gpu as shadow_gpu;
pub use opensun_solar as solar;
pub use opensun_terrain as terrain;

/// Untrusted external geodata parsers and CRS reprojection boundaries.
pub mod providers {
    pub use opensun_provider_cityjson as cityjson;
    pub use opensun_provider_osm as osm;
    pub use opensun_provider_overture as overture;
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
