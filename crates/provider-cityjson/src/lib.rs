//! CityJSON 1.1 LoD building boundary parser.

pub mod crs;
pub(crate) mod geometry;
pub mod parse;

pub use crs::{CrsSpec, lon_lat_to_utm, parse_reference_system, utm_to_lon_lat};
pub use parse::{CityJsonParseOptions, CityJsonParseResult, PROVIDER, parse_cityjson};
