//! Authoritative normalized world model (`opensun-data-model`).
//! Units: metres, radians, UTC epoch milliseconds; WGS84 degrees only at geographic coordinates.

pub mod candidate;
pub mod quality;
pub mod validate;

pub use candidate::{BuildingCandidate, CrossRef};
pub use quality::{
    BuildingQuality, ConflictAlternative, ConflictField, DataQualityIssue, DataQualityLevel,
    DataQualityResult, DataSourceRef, HeightMethod, HeightResult, RoofResult, RoofShape,
    SourceConflict, VegetationQuality, data_quality, is_roof_shape, parse_roof_shape_tag,
};
pub use validate::{
    json_finite_f64, json_non_blank_str, json_value_display, parse_building_obstacle,
    parse_footprint_value, parse_geometry_value, parse_polygon_rings, parse_vegetation_obstacle,
};

use serde::{Deserialize, Serialize};

/// Bare-crown winter direct-beam transmissivity for leafless deciduous canopies
/// (Konarska et al. 2014, *Agricultural and Forest Meteorology* 184, 247-257).
pub const LEAF_OFF_TRANSMISSION: f64 = 0.55;

/// Maximum 2D spatial solar grid cells evaluated in a single request (`64 x 64`).
pub const MAX_SPATIAL_GRID_CELLS: usize = 4096;

/// GeoJSON position: `[lon, lat]` or `[lon, lat, altitude_metres]`, WGS84 degrees.
pub type Position = Vec<f64>;

/// Building footprint: GeoJSON Polygon or MultiPolygon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "coordinates")]
pub enum Footprint {
    Polygon(Vec<Vec<Position>>),
    MultiPolygon(Vec<Vec<Vec<Position>>>),
}

impl Footprint {
    pub fn to_geometry(&self) -> Geometry {
        match self {
            Self::Polygon(rings) => Geometry::Polygon(rings.clone()),
            Self::MultiPolygon(polys) => Geometry::MultiPolygon(polys.clone()),
        }
    }
}

/// GeoJSON geometry subset supported by OpenSun.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "coordinates")]
pub enum Geometry {
    Point(Position),
    LineString(Vec<Position>),
    Polygon(Vec<Vec<Position>>),
    MultiPolygon(Vec<Vec<Vec<Position>>>),
}

impl Geometry {
    pub fn geometry_type_name(&self) -> &'static str {
        match self {
            Self::Point(_) => "Point",
            Self::LineString(_) => "LineString",
            Self::Polygon(_) => "Polygon",
            Self::MultiPolygon(_) => "MultiPolygon",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub provider: String,
    pub source_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeightQuality {
    Surveyed,
    Explicit,
    Derived,
    Levels,
    Inferred,
    Default,
}

impl HeightQuality {
    pub const ALL: [Self; 6] = [
        Self::Surveyed,
        Self::Explicit,
        Self::Derived,
        Self::Levels,
        Self::Inferred,
        Self::Default,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Surveyed => "surveyed",
            Self::Explicit => "explicit",
            Self::Derived => "derived",
            Self::Levels => "levels",
            Self::Inferred => "inferred",
            Self::Default => "default",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "surveyed" => Some(Self::Surveyed),
            "explicit" => Some(Self::Explicit),
            "derived" => Some(Self::Derived),
            "levels" => Some(Self::Levels),
            "inferred" => Some(Self::Inferred),
            "default" => Some(Self::Default),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildingObstacle {
    pub id: String,
    pub footprint: Footprint,
    pub base_height: f64,
    pub roof_height: f64,
    pub height_quality: HeightQuality,
    pub source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<BuildingQuality>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height_method: Option<HeightMethod>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roof: Option<RoofResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflicts: Option<Vec<SourceConflict>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_from: Option<Vec<DataSourceRef>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VegetationKind {
    Tree,
    TreeRow,
    Hedge,
    Wood,
}

impl VegetationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tree => "tree",
            Self::TreeRow => "tree_row",
            Self::Hedge => "hedge",
            Self::Wood => "wood",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tree" => Some(Self::Tree),
            "tree_row" => Some(Self::TreeRow),
            "hedge" => Some(Self::Hedge),
            "wood" => Some(Self::Wood),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LeafType {
    Broadleaved,
    Needleleaved,
    Mixed,
    Unknown,
}

impl LeafType {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "broadleaved" => Some(Self::Broadleaved),
            "needleleaved" => Some(Self::Needleleaved),
            "mixed" => Some(Self::Mixed),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transmission {
    pub direct: f64,
}

/// Half-open day-of-year leaf-on window `[leaf_on_start, leaf_on_end)` in `1..=366`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhenologyWindow {
    pub leaf_on_start: u16,
    pub leaf_on_end: u16,
}

impl PhenologyWindow {
    /// Evaluate whether `day_of_year` (`1..=366`) falls inside `[leaf_on_start, leaf_on_end)`,
    /// including Southern-Hemisphere year-wrap windows (`leaf_on_start > leaf_on_end`).
    pub const fn contains_day(self, day_of_year: u16) -> bool {
        if self.leaf_on_start == self.leaf_on_end {
            false
        } else if self.leaf_on_start < self.leaf_on_end {
            day_of_year >= self.leaf_on_start && day_of_year < self.leaf_on_end
        } else {
            day_of_year >= self.leaf_on_start || day_of_year < self.leaf_on_end
        }
    }
}

/// Evaluate whether `day_of_year` (`1..=366`) falls inside `phenology`.
pub const fn is_leaf_on_day(phenology: PhenologyWindow, day_of_year: u16) -> bool {
    phenology.contains_day(day_of_year)
}

/// Validate finite geographic WGS84 coordinates (`lon` in `[-180, 180]`, `lat` in `[-90, 90]`).
pub fn validate_lon_lat(lon: f64, lat: f64, prefix: &str) -> OpenSunResult<()> {
    if !lon.is_finite() || !(-180.0..=180.0).contains(&lon) {
        return Err(Failure::malformed(format!(
            "{prefix}.lon must be finite in [-180, 180] degrees, got {lon}"
        )));
    }
    if !lat.is_finite() || !(-90.0..=90.0).contains(&lat) {
        return Err(Failure::malformed(format!(
            "{prefix}.lat must be finite in [-90, 90] degrees, got {lat}"
        )));
    }
    Ok(())
}

/// Validate all rings (including interior holes) in `faces_3d`, strip duplicate closing vertices,
/// skip degenerate `< 3`-vertex outer rings (such as `[A, B, A]`), and report whether any face
/// carried interior hole rings.
pub fn extract_roof_outer_rings_positions(
    faces_3d: &[Vec<Vec<Position>>],
    default_rel_z: f64,
) -> OpenSunResult<(Vec<&[Position]>, bool)> {
    let z_of = |pos: &Position| pos.get(2).copied().unwrap_or(default_rel_z);
    let mut has_interior_hole = false;
    let mut outer_rings = Vec::with_capacity(faces_3d.len());

    for face in faces_3d {
        if face.len() > 1 {
            has_interior_hole = true;
        }
        for ring in face {
            for pos in ring {
                if pos.len() < 2
                    || !pos[0].is_finite()
                    || !pos[1].is_finite()
                    || pos.get(2).is_some_and(|z| !z.is_finite())
                {
                    return Err(Failure::malformed(
                        "3D roof face ring contains invalid position",
                    ));
                }
            }
        }
        let Some(outer) = face.first() else {
            continue;
        };
        let n = outer.len();
        if n == 0 {
            continue;
        }
        let closed = n >= 2
            && outer[n - 1][0] == outer[0][0]
            && outer[n - 1][1] == outer[0][1]
            && z_of(&outer[n - 1]) == z_of(&outer[0]);
        let count = if closed { n - 1 } else { n };
        if count >= 3 {
            outer_rings.push(&outer[..count]);
        }
    }

    Ok((outer_rings, has_interior_hole))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VegetationObstacle {
    pub id: String,
    pub geometry: Geometry,
    pub base_height: f64,
    pub top_height: f64,
    pub transmission: Transmission,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phenology: Option<PhenologyWindow>,
    pub source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<VegetationKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crown_diameter_metres: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaf_type: Option<LeafType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<VegetationQuality>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SceneOrigin {
    pub lon: f64,
    pub lat: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TerrainModel {
    #[serde(rename = "DTM")]
    Dtm,
    #[serde(rename = "DSM")]
    Dsm,
    #[serde(rename = "unknown")]
    Unknown,
}

impl TerrainModel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dtm => "DTM",
            Self::Dsm => "DSM",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerrainRef {
    pub provider: String,
    pub dataset_id: String,
    pub resolution_metres: f64,
    pub model: TerrainModel,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertical_datum: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<DataQualityResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub origin: SceneOrigin,
    pub buildings: Vec<BuildingObstacle>,
    pub vegetation: Vec<VegetationObstacle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terrain: Option<TerrainRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Failure {
    MalformedInput {
        detail: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<String>,
    },
    ProviderUnavailable {
        detail: String,
        provider: String,
    },
    UnsupportedCapability {
        detail: String,
    },
    DataLimitation {
        detail: String,
        #[serde(rename = "marchedMetres", skip_serializing_if = "Option::is_none")]
        marched_metres: Option<f64>,
        #[serde(rename = "maxDistanceMetres", skip_serializing_if = "Option::is_none")]
        max_distance_metres: Option<f64>,
    },
}

impl Failure {
    pub fn malformed(detail: impl Into<String>) -> Self {
        Self::MalformedInput {
            detail: detail.into(),
            source: None,
        }
    }

    pub fn malformed_with_source(detail: impl Into<String>, source: impl Into<String>) -> Self {
        Self::MalformedInput {
            detail: detail.into(),
            source: Some(source.into()),
        }
    }

    pub fn provider_unavailable(provider: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::ProviderUnavailable {
            detail: detail.into(),
            provider: provider.into(),
        }
    }

    pub fn unsupported(detail: impl Into<String>) -> Self {
        Self::UnsupportedCapability {
            detail: detail.into(),
        }
    }

    pub fn limitation(detail: impl Into<String>) -> Self {
        Self::DataLimitation {
            detail: detail.into(),
            marched_metres: None,
            max_distance_metres: None,
        }
    }

    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::MalformedInput { .. } => "malformed-input",
            Self::ProviderUnavailable { .. } => "provider-unavailable",
            Self::UnsupportedCapability { .. } => "unsupported-capability",
            Self::DataLimitation { .. } => "data-limitation",
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            Self::MalformedInput { detail, .. }
            | Self::ProviderUnavailable { detail, .. }
            | Self::UnsupportedCapability { detail }
            | Self::DataLimitation { detail, .. } => detail,
        }
    }

    pub fn display_text(&self) -> String {
        format!("{}: {}", self.kind_str(), self.detail())
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display_text())
    }
}

impl std::error::Error for Failure {}

pub type OpenSunResult<T> = std::result::Result<T, Failure>;
