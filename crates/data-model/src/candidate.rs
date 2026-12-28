//! Provider candidate stage between raw external data and conflated `BuildingObstacle`.

use crate::{DataQualityResult, DataSourceRef, Footprint, HeightResult, RoofResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossRef {
    pub provider: String,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildingCandidate {
    pub candidate_id: String,
    pub footprint: Footprint,
    pub footprint_quality: DataQualityResult,
    pub base_height: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<HeightResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roof: Option<RoofResult>,
    pub source: DataSourceRef,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cross_refs: Vec<CrossRef>,
    #[serde(default)]
    pub is_part: bool,
}
