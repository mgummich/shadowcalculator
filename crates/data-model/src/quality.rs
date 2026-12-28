//! Multi-dimensional data quality and provenance contracts.
//! Quality dimensions stay separate — no single global confidence score.

use crate::HeightQuality;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DataQualityLevel {
    Authoritative,
    Explicit,
    Derived,
    Inferred,
    Default,
    Unknown,
}

impl DataQualityLevel {
    pub fn rank(self) -> u8 {
        match self {
            Self::Authoritative => 5,
            Self::Explicit => 4,
            Self::Derived => 3,
            Self::Inferred => 2,
            Self::Default => 1,
            Self::Unknown => 0,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Authoritative => "authoritative",
            Self::Explicit => "explicit",
            Self::Derived => "derived",
            Self::Inferred => "inferred",
            Self::Default => "default",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DataQualityIssue {
    MissingHeight,
    InferredHeight,
    DefaultHeight,
    CoarseTerrain,
    UnknownRoof,
    IncompleteVegetation,
    StaleSource,
    ProviderConflict,
    ApproximateTransmission,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataSourceRef {
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl DataSourceRef {
    pub fn new(provider: impl Into<String>, source_id: Option<String>) -> Self {
        Self {
            provider: provider.into(),
            source_id,
            dataset: None,
            version: None,
        }
    }

    pub fn key(&self) -> String {
        format!(
            "{}:{}",
            self.provider,
            self.source_id.as_deref().unwrap_or("")
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataQualityResult {
    pub level: DataQualityLevel,
    pub issues: Vec<DataQualityIssue>,
    pub sources: Vec<DataSourceRef>,
    pub assumptions: Vec<String>,
}

pub fn data_quality(
    level: DataQualityLevel,
    source: DataSourceRef,
    issues: Vec<DataQualityIssue>,
    assumptions: Vec<String>,
) -> DataQualityResult {
    DataQualityResult {
        level,
        issues,
        sources: vec![source],
        assumptions,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeightMethod {
    AuthoritativeLod,
    ExplicitTag,
    GeometryDerived,
    Levels,
    TypeInference,
    FallbackConstant,
}

impl HeightMethod {
    pub const ALL: [Self; 6] = [
        Self::AuthoritativeLod,
        Self::ExplicitTag,
        Self::GeometryDerived,
        Self::Levels,
        Self::TypeInference,
        Self::FallbackConstant,
    ];

    pub fn rank(self) -> u8 {
        match self {
            Self::AuthoritativeLod => 5,
            Self::ExplicitTag => 4,
            Self::GeometryDerived => 3,
            Self::Levels => 2,
            Self::TypeInference => 1,
            Self::FallbackConstant => 0,
        }
    }

    /// Authoritative mapping from `HeightMethod` to the `DataQualityLevel` it may claim.
    pub fn level(self) -> DataQualityLevel {
        match self {
            Self::AuthoritativeLod => DataQualityLevel::Authoritative,
            Self::ExplicitTag => DataQualityLevel::Explicit,
            Self::GeometryDerived | Self::Levels => DataQualityLevel::Derived,
            Self::TypeInference => DataQualityLevel::Inferred,
            Self::FallbackConstant => DataQualityLevel::Default,
        }
    }

    pub fn legacy_height_quality(self) -> HeightQuality {
        match self {
            Self::AuthoritativeLod => HeightQuality::Surveyed,
            Self::ExplicitTag => HeightQuality::Explicit,
            Self::GeometryDerived => HeightQuality::Derived,
            Self::Levels => HeightQuality::Levels,
            Self::TypeInference => HeightQuality::Inferred,
            Self::FallbackConstant => HeightQuality::Default,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthoritativeLod => "authoritative-lod",
            Self::ExplicitTag => "explicit-tag",
            Self::GeometryDerived => "geometry-derived",
            Self::Levels => "levels",
            Self::TypeInference => "type-inference",
            Self::FallbackConstant => "fallback-constant",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeightResult {
    pub value: f64,
    pub method: HeightMethod,
    pub quality: DataQualityResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RoofShape {
    Flat,
    Gabled,
    Hipped,
    Pyramidal,
    Skillion,
    Dome,
    Other,
    Unknown,
}

impl RoofShape {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Gabled => "gabled",
            Self::Hipped => "hipped",
            Self::Pyramidal => "pyramidal",
            Self::Skillion => "skillion",
            Self::Dome => "dome",
            Self::Other => "other",
            Self::Unknown => "unknown",
        }
    }
}

pub fn is_roof_shape(raw: &str) -> bool {
    matches!(
        raw,
        "flat" | "gabled" | "hipped" | "pyramidal" | "skillion" | "dome" | "other" | "unknown"
    )
}

pub fn parse_roof_shape_tag(raw: &str) -> RoofShape {
    match raw {
        "flat" => RoofShape::Flat,
        "gabled" => RoofShape::Gabled,
        "hipped" => RoofShape::Hipped,
        "pyramidal" => RoofShape::Pyramidal,
        "skillion" => RoofShape::Skillion,
        "dome" => RoofShape::Dome,
        "unknown" => RoofShape::Unknown,
        _ => RoofShape::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoofResult {
    pub shape: RoofShape,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ridge_height: Option<f64>,
    pub quality: DataQualityResult,
    /// Optional surveyed 3D roof surface polygons (`[outer_ring, ...hole_rings]` of `[lon, lat, height_above_base_m]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces_3d: Vec<Vec<Vec<crate::Position>>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildingQuality {
    pub footprint: DataQualityResult,
    pub height: DataQualityResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roof: Option<DataQualityResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VegetationQuality {
    pub geometry: DataQualityResult,
    pub height: DataQualityResult,
    pub transmission: DataQualityResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictField {
    Footprint,
    Height,
    Roof,
}

impl ConflictField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Footprint => "footprint",
            Self::Height => "height",
            Self::Roof => "roof",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictAlternative {
    pub source: DataSourceRef,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceConflict {
    pub field: ConflictField,
    pub reason: String,
    pub selected: DataSourceRef,
    pub alternatives: Vec<ConflictAlternative>,
}
