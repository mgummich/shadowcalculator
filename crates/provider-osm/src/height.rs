//! Building height and roof resolution from OSM tags.

use crate::length::parse_length_metres;
use opensun_data_model::{
    BuildingCandidate, DataQualityIssue, DataQualityLevel, DataQualityResult, DataSourceRef,
    Footprint, HeightMethod, HeightQuality, HeightResult, RoofResult, RoofShape,
    parse_roof_shape_tag,
};
use std::collections::BTreeMap;

pub const PROVIDER: &str = "osm";

const DEFAULT_FLOOR_HEIGHT_M: f64 = 3.0;
const DEFAULT_BUILDING_HEIGHT_M: f64 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OsmParseOptions {
    /// Metres per storey for `building:levels`. Default `3.0`.
    pub floor_height_metres: f64,
    /// Blanket fallback when a building states nothing about its height. Default `8.0`.
    pub default_building_height_metres: f64,
}

impl Default for OsmParseOptions {
    fn default() -> Self {
        Self {
            floor_height_metres: DEFAULT_FLOOR_HEIGHT_M,
            default_building_height_metres: DEFAULT_BUILDING_HEIGHT_M,
        }
    }
}

pub type Tags = BTreeMap<String, String>;

/// Typical heights by OSM building type. Emitted only with `HeightMethod::TypeInference`.
fn building_type_height_m(building_type: &str) -> Option<f64> {
    match building_type {
        "house" => Some(6.0),
        "detached" => Some(6.0),
        "semidetached_house" => Some(6.0),
        "terrace" => Some(8.0),
        "bungalow" => Some(4.0),
        "garage" => Some(2.5),
        "garages" => Some(2.5),
        "shed" => Some(2.5),
        "hut" => Some(2.5),
        "carport" => Some(2.5),
        "roof" => Some(3.0),
        "apartments" => Some(12.0),
        "residential" => Some(9.0),
        "office" => Some(15.0),
        "commercial" => Some(9.0),
        "retail" => Some(6.0),
        "supermarket" => Some(6.0),
        "industrial" => Some(8.0),
        "warehouse" => Some(9.0),
        "school" => Some(9.0),
        "university" => Some(12.0),
        "hospital" => Some(20.0),
        "church" => Some(15.0),
        "cathedral" => Some(25.0),
        "chapel" => Some(8.0),
        "barn" => Some(7.0),
        "greenhouse" => Some(4.0),
        _ => None,
    }
}

/// Length tag lookup distinguishing absent from present-but-unparseable.
#[derive(Debug, Clone, PartialEq)]
pub enum TagLength {
    Absent,
    Ok(f64),
    Bad(String),
}

pub fn tag_length(tags: &Tags, key: &str) -> TagLength {
    let Some(raw) = tags.get(key) else {
        return TagLength::Absent;
    };
    if raw.trim().is_empty() {
        return TagLength::Absent;
    }
    match parse_length_metres(raw) {
        Some(m) if m >= 0.0 => TagLength::Ok(m),
        _ => TagLength::Bad(raw.clone()),
    }
}

fn parse_plain_decimal(text: &str, allow_negative: bool) -> Option<f64> {
    let digits_part = if allow_negative {
        text.strip_prefix('-').unwrap_or(text)
    } else {
        text
    };
    let valid = match digits_part.split_once('.') {
        None => !digits_part.is_empty() && digits_part.bytes().all(|b| b.is_ascii_digit()),
        Some((int_p, frac_p)) => {
            !int_p.is_empty()
                && !frac_p.is_empty()
                && int_p.bytes().all(|b| b.is_ascii_digit())
                && frac_p.bytes().all(|b| b.is_ascii_digit())
        }
    };
    if !valid {
        return None;
    }
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn tag_levels(tags: &Tags, key: &str, allow_negative: bool) -> TagLength {
    let Some(raw) = tags.get(key) else {
        return TagLength::Absent;
    };
    let text = raw.trim();
    if text.is_empty() {
        return TagLength::Absent;
    }
    match parse_plain_decimal(text, allow_negative) {
        Some(n) => TagLength::Ok(n),
        None => TagLength::Bad(raw.clone()),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTop {
    pub metres: f64,
    pub method: HeightMethod,
    pub assumptions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedBuildingHeight {
    pub base_height: f64,
    /// Absent when OSM states nothing about the height.
    pub top: Option<ResolvedTop>,
}

enum StatedTop {
    Absent,
    Bad(String),
    Ok(ResolvedTop),
}

fn resolve_stated_top(tags: &Tags, floor: f64) -> StatedTop {
    for key in ["height", "building:height"] {
        match tag_length(tags, key) {
            TagLength::Bad(raw) => {
                return StatedTop::Bad(format!("{key}=\"{raw}\" is not a length"));
            }
            TagLength::Ok(metres) => {
                return StatedTop::Ok(ResolvedTop {
                    metres,
                    method: HeightMethod::ExplicitTag,
                    assumptions: Vec::new(),
                });
            }
            TagLength::Absent => {}
        }
    }

    match tag_levels(tags, "building:levels", false) {
        TagLength::Bad(raw) => {
            return StatedTop::Bad(format!("building:levels=\"{raw}\" is not a number"));
        }
        TagLength::Ok(levels) => {
            let raw = tags.get("building:levels").map(|s| s.trim()).unwrap_or("");
            return StatedTop::Ok(ResolvedTop {
                metres: levels * floor,
                method: HeightMethod::Levels,
                assumptions: vec![format!("{floor} m per storey (building:levels={raw})")],
            });
        }
        TagLength::Absent => {}
    }

    let btype = tags.get("building").or_else(|| tags.get("building:part"));
    if let Some(btype) = btype
        && let Some(inferred) = building_type_height_m(btype)
    {
        return StatedTop::Ok(ResolvedTop {
            metres: inferred,
            method: HeightMethod::TypeInference,
            assumptions: vec![format!(
                "typical height for building={btype} ({inferred} m)"
            )],
        });
    }

    StatedTop::Absent
}

/// Blanket fallback constant, applied only by legacy obstacle callers that must always produce a height.
pub fn fallback_top(tags: &Tags, options: &OsmParseOptions) -> ResolvedTop {
    let metres = options.default_building_height_metres;
    let btype = tags
        .get("building")
        .or_else(|| tags.get("building:part"))
        .map(String::as_str)
        .unwrap_or("yes");
    ResolvedTop {
        metres,
        method: HeightMethod::FallbackConstant,
        assumptions: vec![format!("blanket {metres} m default for building={btype}")],
    }
}

/// Validate a resolved top height against the base height.
pub fn validate_top(top: &ResolvedTop, base_height: f64) -> Option<String> {
    if top.metres <= base_height {
        Some(format!(
            "roof height {} m is not above base height {} m",
            top.metres, base_height
        ))
    } else {
        None
    }
}

/// Resolve base height plus, when OSM states one, the top height.
/// Never applies the fallback constant.
pub fn resolve_building_height(
    tags: &Tags,
    options: &OsmParseOptions,
) -> Result<ResolvedBuildingHeight, String> {
    let floor = options.floor_height_metres;

    let base_height = match tag_length(tags, "min_height") {
        TagLength::Bad(raw) => return Err(format!("min_height=\"{raw}\" is not a length")),
        TagLength::Ok(metres) => metres,
        TagLength::Absent => match tag_levels(tags, "building:min_level", true) {
            TagLength::Bad(raw) => {
                return Err(format!("building:min_level=\"{raw}\" is not a number"));
            }
            TagLength::Ok(levels) => levels * floor,
            TagLength::Absent => 0.0,
        },
    };

    match resolve_stated_top(tags, floor) {
        StatedTop::Bad(reason) => Err(reason),
        StatedTop::Absent => Ok(ResolvedBuildingHeight {
            base_height,
            top: None,
        }),
        StatedTop::Ok(top) => {
            if let Some(err) = validate_top(&top, base_height) {
                return Err(err);
            }
            Ok(ResolvedBuildingHeight {
                base_height,
                top: Some(top),
            })
        }
    }
}

/// Legacy `HeightQuality` for the obstacle path.
pub fn legacy_height_quality(method: HeightMethod) -> HeightQuality {
    match method {
        HeightMethod::ExplicitTag => HeightQuality::Explicit,
        HeightMethod::Levels => HeightQuality::Levels,
        HeightMethod::TypeInference => HeightQuality::Inferred,
        HeightMethod::FallbackConstant => HeightQuality::Default,
        HeightMethod::AuthoritativeLod | HeightMethod::GeometryDerived => HeightQuality::Inferred,
    }
}

fn build_height_result(top: &ResolvedTop, source_id: &str) -> HeightResult {
    let issues = match top.method {
        HeightMethod::TypeInference => vec![DataQualityIssue::InferredHeight],
        HeightMethod::FallbackConstant => vec![DataQualityIssue::DefaultHeight],
        _ => Vec::new(),
    };
    HeightResult {
        value: top.metres,
        method: top.method,
        quality: DataQualityResult {
            level: top.method.level(),
            issues,
            sources: vec![DataSourceRef::new(PROVIDER, Some(source_id.to_string()))],
            assumptions: top.assumptions.clone(),
        },
    }
}

fn build_roof_result(
    tags: &Tags,
    source_id: &str,
    building_height_metres: Option<f64>,
) -> RoofResult {
    let shape_tag = tags.get("roof:shape");
    let shape = match shape_tag {
        None => RoofShape::Unknown,
        Some(raw) => parse_roof_shape_tag(raw),
    };
    let ridge_height = match (tag_length(tags, "roof:height"), building_height_metres) {
        (TagLength::Ok(rh), Some(bh)) if rh > bh => Some(rh),
        _ => None,
    };
    let level = if shape_tag.is_none() {
        DataQualityLevel::Unknown
    } else {
        DataQualityLevel::Explicit
    };
    let issues = if shape == RoofShape::Unknown {
        vec![DataQualityIssue::UnknownRoof]
    } else {
        Vec::new()
    };
    let assumptions = if ridge_height.is_some() {
        vec![
            "roof:height read as an absolute ridge elevation; OSM states neither that tag's datum nor the building height's"
                .to_string(),
        ]
    } else {
        Vec::new()
    };

    RoofResult {
        shape,
        ridge_height,
        quality: DataQualityResult {
            level,
            issues,
            sources: vec![DataSourceRef::new(PROVIDER, Some(source_id.to_string()))],
            assumptions,
        },
        faces_3d: Vec::new(),
    }
}

/// Build an OSM `BuildingCandidate`. `height` is absent when OSM says nothing;
/// `roof` is always present.
pub fn build_building_candidate(
    id: &str,
    tags: &Tags,
    footprint: Footprint,
    resolved: &ResolvedBuildingHeight,
) -> BuildingCandidate {
    let height = resolved
        .top
        .as_ref()
        .map(|top| build_height_result(top, id));
    let roof = build_roof_result(tags, id, height.as_ref().map(|h| h.value));
    let is_part = tags.get("building:part").is_some_and(|v| v != "no");
    let source = DataSourceRef::new(PROVIDER, Some(id.to_string()));

    BuildingCandidate {
        candidate_id: format!("{PROVIDER}:{id}"),
        footprint,
        footprint_quality: DataQualityResult {
            level: DataQualityLevel::Explicit,
            issues: Vec::new(),
            sources: vec![source.clone()],
            assumptions: Vec::new(),
        },
        base_height: resolved.base_height,
        height,
        roof: Some(roof),
        source,
        cross_refs: Vec::new(),
        is_part,
    }
}
