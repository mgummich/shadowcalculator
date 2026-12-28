//! CityJSON 1.1 LoD building boundary parser.

pub(crate) mod geometry;
pub mod parse;

pub use parse::{CityJsonParseOptions, CityJsonParseResult, PROVIDER, parse_cityjson};
