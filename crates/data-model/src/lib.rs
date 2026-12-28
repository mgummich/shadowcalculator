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
    parse_building_obstacle, parse_footprint_value, parse_geometry_value, parse_polygon_rings,
    parse_vegetation_obstacle,
};

use serde::{Deserialize, Serialize};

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

pub type OpenSunResult<T> = std::result::Result<T, Failure>;
