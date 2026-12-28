//! Vegetation classification, crown geometry, phenology, and multi-dimensional quality/provenance.

use crate::height::{PROVIDER, TagLength, Tags, tag_length};
use opensun_data_model::{
    DataQualityIssue, DataQualityLevel, DataQualityResult, DataSourceRef, Failure, Geometry,
    LeafType, OpenSunResult, PhenologyWindow, Position, VegetationKind, VegetationObstacle,
    VegetationQuality, parse_vegetation_obstacle,
};
use serde_json::json;

/// Default mid-size street tree crown radius when `diameter_crown` is absent.
pub const DEFAULT_CROWN_RADIUS_M: f64 = 3.0;

const NEEDLELEAVED_TRANSMISSION: f64 = 0.03;
const CROWN_SEGMENTS: usize = 12;
const LEAF_ON_NH_START: u16 = 121;
const LEAF_ON_NH_END: u16 = 305;
const METRES_PER_DEGREE_LAT: f64 = 111_320.0;

fn default_height(kind: VegetationKind) -> f64 {
    match kind {
        VegetationKind::Tree | VegetationKind::TreeRow => 10.0,
        VegetationKind::Hedge => 1.5,
        VegetationKind::Wood => 15.0,
    }
}

fn default_transmission(kind: VegetationKind) -> f64 {
    match kind {
        VegetationKind::Tree | VegetationKind::TreeRow | VegetationKind::Wood => 0.05,
        VegetationKind::Hedge => 0.1,
    }
}

pub fn veg_kind(tags: &Tags) -> Option<VegetationKind> {
    if tags.get("natural").map(String::as_str) == Some("tree") {
        return Some(VegetationKind::Tree);
    }
    if tags.get("natural").map(String::as_str) == Some("tree_row") {
        return Some(VegetationKind::TreeRow);
    }
    if tags.get("barrier").map(String::as_str) == Some("hedge") {
        return Some(VegetationKind::Hedge);
    }
    if tags.get("natural").map(String::as_str) == Some("wood")
        || tags.get("landuse").map(String::as_str) == Some("forest")
    {
        return Some(VegetationKind::Wood);
    }
    None
}

/// Approximate circular crown as a closed 12-gon in WGS84 `[lon, lat]`.
pub fn crown_ring(lon: f64, lat: f64, radius_m: f64) -> Vec<Position> {
    let d_lat = radius_m / METRES_PER_DEGREE_LAT;
    let d_lon = d_lat / lat.to_radians().cos().max(1e-6);
    let mut ring = Vec::with_capacity(CROWN_SEGMENTS + 1);
    for i in 0..CROWN_SEGMENTS {
        let angle = (2.0 * std::f64::consts::PI * (i as f64)) / (CROWN_SEGMENTS as f64);
        ring.push(vec![lon + d_lon * angle.cos(), lat + d_lat * angle.sin()]);
    }
    let first = ring[0].clone();
    ring.push(first);
    ring
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopSource {
    Height,
    EstHeight,
    Default,
}

fn vegetation_heights(tags: &Tags, kind: VegetationKind) -> Result<(f64, f64, TopSource), String> {
    let h = tag_length(tags, "height");
    if let TagLength::Bad(raw) = h {
        return Err(format!("height=\"{raw}\" is not a length"));
    }

    let (top, top_source) = match h {
        TagLength::Ok(metres) => (metres, TopSource::Height),
        TagLength::Absent => match tag_length(tags, "est_height") {
            TagLength::Bad(raw) => return Err(format!("est_height=\"{raw}\" is not a length")),
            TagLength::Ok(metres) => (metres, TopSource::EstHeight),
            TagLength::Absent => (default_height(kind), TopSource::Default),
        },
        TagLength::Bad(_) => unreachable!(),
    };

    let base = match tag_length(tags, "min_height") {
        TagLength::Bad(raw) => return Err(format!("min_height=\"{raw}\" is not a length")),
        TagLength::Ok(metres) => metres,
        TagLength::Absent => 0.0,
    };

    if top <= base {
        return Err(format!("top height {top} m is not above base {base} m"));
    }
    Ok((base, top, top_source))
}

fn vegetation_transmission(tags: &Tags, kind: VegetationKind) -> f64 {
    if tags.get("leaf_type").map(String::as_str) == Some("needleleaved") {
        NEEDLELEAVED_TRANSMISSION
    } else {
        default_transmission(kind)
    }
}

/// Deciduous leaf-on day-of-year window: NH `[121, 305)`, SH (`lat < 0`) `[305, 121)`.
pub fn phenology(tags: &Tags, lat: f64) -> Option<PhenologyWindow> {
    if tags.get("leaf_cycle").map(String::as_str) != Some("deciduous") {
        return None;
    }
    if lat >= 0.0 {
        Some(PhenologyWindow {
            leaf_on_start: LEAF_ON_NH_START,
            leaf_on_end: LEAF_ON_NH_END,
        })
    } else {
        Some(PhenologyWindow {
            leaf_on_start: LEAF_ON_NH_END,
            leaf_on_end: LEAF_ON_NH_START,
        })
    }
}

fn leaf_type(tags: &Tags) -> LeafType {
    match tags.get("leaf_type").map(String::as_str) {
        Some("broadleaved") => LeafType::Broadleaved,
        Some("needleleaved") => LeafType::Needleleaved,
        Some("mixed") => LeafType::Mixed,
        _ => LeafType::Unknown,
    }
}

fn leaf_type_str(lt: LeafType) -> &'static str {
    match lt {
        LeafType::Broadleaved => "broadleaved",
        LeafType::Needleleaved => "needleleaved",
        LeafType::Mixed => "mixed",
        LeafType::Unknown => "unknown",
    }
}

/// How the vegetation geometry was obtained: OSM's own line/ring, or a crown circle synthesised from a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GeometryProvenance {
    Explicit,
    Derived { radius_m: f64, from_tag: bool },
}

fn build_vegetation_quality(
    source_id: &str,
    kind: VegetationKind,
    top_source: TopSource,
    geometry: GeometryProvenance,
    transmission_value: f64,
) -> VegetationQuality {
    let source = DataSourceRef::new(PROVIDER, Some(source_id.to_string()));

    let geometry_quality = match geometry {
        GeometryProvenance::Explicit => DataQualityResult {
            level: DataQualityLevel::Explicit,
            issues: Vec::new(),
            sources: vec![source.clone()],
            assumptions: Vec::new(),
        },
        GeometryProvenance::Derived { radius_m, from_tag } => DataQualityResult {
            level: DataQualityLevel::Derived,
            issues: Vec::new(),
            sources: vec![source.clone()],
            assumptions: vec![if from_tag {
                format!("circular crown of radius {radius_m} m from diameter_crown")
            } else {
                format!("circular crown of radius {radius_m} m (default; no diameter_crown tag)")
            }],
        },
    };

    let height_quality = match top_source {
        TopSource::Default => DataQualityResult {
            level: DataQualityLevel::Default,
            issues: vec![DataQualityIssue::IncompleteVegetation],
            sources: vec![source.clone()],
            assumptions: vec![format!(
                "{} m default height for {}",
                default_height(kind),
                kind.as_str()
            )],
        },
        TopSource::Height | TopSource::EstHeight => DataQualityResult {
            level: DataQualityLevel::Explicit,
            issues: Vec::new(),
            sources: vec![source.clone()],
            assumptions: Vec::new(),
        },
    };

    let transmission_assumption = if kind == VegetationKind::Hedge {
        format!(
            "{transmission_value} canopy transmission for hedge — UNCITED placeholder, no measurement source"
        )
    } else {
        format!(
            "{transmission_value} canopy transmission for leaf-on {} canopy (Konarska et al. 2014; SOLWEIG ~0.03)",
            kind.as_str()
        )
    };
    let transmission_quality = DataQualityResult {
        level: DataQualityLevel::Inferred,
        issues: vec![DataQualityIssue::ApproximateTransmission],
        sources: vec![source],
        assumptions: vec![transmission_assumption],
    };

    VegetationQuality {
        geometry: geometry_quality,
        height: height_quality,
        transmission: transmission_quality,
    }
}

/// Build a validated `VegetationObstacle` routing through `opensun_data_model::parse_vegetation_obstacle`.
pub fn build_vegetation(
    id: &str,
    tags: &Tags,
    kind: VegetationKind,
    geometry: &Geometry,
    lat: f64,
    geometry_provenance: GeometryProvenance,
) -> OpenSunResult<VegetationObstacle> {
    let (base, top, top_source) = match vegetation_heights(tags, kind) {
        Ok(v) => v,
        Err(reason) => return Err(Failure::malformed(reason)),
    };

    let transmission_value = vegetation_transmission(tags, kind);
    let pheno = phenology(tags, lat);
    let crown = tag_length(tags, "diameter_crown");
    let lt = leaf_type(tags);
    let quality = build_vegetation_quality(
        id,
        kind,
        top_source,
        geometry_provenance,
        transmission_value,
    );

    let mut raw = json!({
        "id": id,
        "geometry": geometry,
        "baseHeight": base,
        "topHeight": top,
        "transmission": { "direct": transmission_value },
        "source": { "provider": PROVIDER, "sourceId": id },
        "kind": kind.as_str(),
        "leafType": leaf_type_str(lt),
    });

    if let Some(obj) = raw.as_object_mut() {
        if let Some(pw) = pheno {
            obj.insert(
                "phenology".to_string(),
                json!({
                    "leafOnStart": pw.leaf_on_start,
                    "leafOnEnd": pw.leaf_on_end,
                }),
            );
        }
        if let TagLength::Ok(metres) = crown {
            obj.insert("crownDiameterMetres".to_string(), json!(metres));
        }
    }

    parse_vegetation_obstacle(&raw, Some(quality))
}
