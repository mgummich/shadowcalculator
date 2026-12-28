//! Overture Maps buildings theme boundary parser.

pub mod parse;

pub use parse::{
    OvertureParseOptions, OvertureParseResult, PROVIDER, normalise_osm_record_id,
    parse_overture_buildings,
};
