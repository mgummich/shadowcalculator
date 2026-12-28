//! Overpass transport and OSM building/vegetation boundary parser.

pub(crate) mod geometry;
pub(crate) mod height;
pub(crate) mod length;
pub mod parse;
pub mod transport;
pub(crate) mod vegetation;

pub use height::{OsmParseOptions, PROVIDER};
pub use parse::{
    OsmCandidateResult, OsmParseResult, parse_overpass_candidates, parse_overpass_json,
};
pub use transport::{
    BBox, CLIENT_HEADROOM_MS, DEFAULT_ENDPOINT, DEFAULT_SERVER_TIMEOUT_MS, OverpassBBox,
    OverpassFetchError, OverpassRawResponse, OverpassTransport, build_query, fetch_overpass,
};
