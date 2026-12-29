//! Cross-provider building conflation: deterministic union-find dedup, field-level selection,
//! and conflict recording without averaging.

use crate::footprint_overlap::{
    MetricFootprint, bounds_disjoint, centroid_distance_metres, footprint_iou, to_metric_footprint,
};
use opensun_data_model::{
    BuildingCandidate, BuildingObstacle, BuildingQuality, ConflictAlternative, ConflictField,
    DataQualityIssue, DataQualityLevel, DataQualityResult, DataSourceRef, HeightMethod,
    HeightResult, RoofResult, RoofShape, SceneOrigin, Source, SourceConflict,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MIN_MERGE_IOU: f64 = 0.6;
const MAX_MERGE_CENTROID_M: f64 = 25.0;
const FOOTPRINT_AGREEMENT_IOU: f64 = 0.9;
const HEIGHT_CONFLICT_ABS_M: f64 = 2.0;
const HEIGHT_CONFLICT_REL: f64 = 0.15;
const DEFAULT_BUILDING_HEIGHT_M: f64 = 8.0;
const DEFAULT_PROVIDER_TRUST: &[&str] = &["cityjson", "overture", "osm"];

#[derive(Debug, Clone, Default)]
pub struct ConflateOptions {
    pub default_building_height_metres: Option<f64>,
    pub provider_trust: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MatchedBy {
    Single,
    CrossReference,
    Geometry,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateGroup {
    pub id: String,
    pub members: Vec<BuildingCandidate>,
    pub matched_by: MatchedBy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflateMetrics {
    pub candidate_count: usize,
    pub building_count: usize,
    pub dedup_matches: usize,
    pub cross_reference_matches: usize,
    pub geometry_matches: usize,
    pub conflicts: usize,
    pub height_by_method: BTreeMap<String, usize>,
}

pub fn zero_height_by_method() -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for method in HeightMethod::ALL {
        m.insert(method.as_str().to_string(), 0);
    }
    m
}

pub fn no_conflation_metrics() -> ConflateMetrics {
    ConflateMetrics {
        candidate_count: 0,
        building_count: 0,
        dedup_matches: 0,
        cross_reference_matches: 0,
        geometry_matches: 0,
        conflicts: 0,
        height_by_method: zero_height_by_method(),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflateResult {
    pub buildings: Vec<BuildingObstacle>,
    pub groups: Vec<CandidateGroup>,
    pub metrics: ConflateMetrics,
}

fn trust_rank(provider: &str, trust: &[String]) -> usize {
    trust
        .iter()
        .position(|p| p == provider)
        .unwrap_or(trust.len())
}

fn best_by<'a, T, FPick, FRank>(
    member_indices: &[usize],
    candidates: &'a [BuildingCandidate],
    pick: FPick,
    rank: FRank,
    trust: &[String],
) -> Option<(usize, &'a BuildingCandidate, T)>
where
    FPick: Fn(&'a BuildingCandidate) -> Option<T>,
    FRank: Fn(&T) -> i32,
{
    let mut best: Option<(usize, &'a BuildingCandidate, T)> = None;
    for &idx in member_indices {
        let c = &candidates[idx];
        let Some(val) = pick(c) else {
            continue;
        };
        let Some((_, best_c, best_val)) = &best else {
            best = Some((idx, c, val));
            continue;
        };
        let d = rank(&val) - rank(best_val);
        if d > 0 {
            best = Some((idx, c, val));
            continue;
        }
        if d < 0 {
            continue;
        }
        let tc = trust_rank(&c.source.provider, trust);
        let tb = trust_rank(&best_c.source.provider, trust);
        if tc < tb || (tc == tb && c.candidate_id < best_c.candidate_id) {
            best = Some((idx, c, val));
        }
    }
    best
}

struct DisjointSet {
    parent: Vec<usize>,
}

impl DisjointSet {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }
    fn find(&mut self, mut i: usize) -> usize {
        let mut r = i;
        while self.parent[r] != r {
            r = self.parent[r];
        }
        while self.parent[i] != r {
            let next = self.parent[i];
            self.parent[i] = r;
            i = next;
        }
        r
    }
    fn union(&mut self, a: usize, b: usize) -> bool {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return false;
        }
        if ra < rb {
            self.parent[rb] = ra;
        } else {
            self.parent[ra] = rb;
        }
        true
    }
}

fn may_merge_geometrically(a: &BuildingCandidate, b: &BuildingCandidate) -> bool {
    a.source.provider != b.source.provider && a.is_part == b.is_part
}

fn tied_by_cross_ref(members: &[BuildingCandidate]) -> bool {
    members.iter().any(|a| {
        members.iter().any(|b| {
            a.candidate_id != b.candidate_id
                && may_merge_geometrically(a, b)
                && a.cross_refs.iter().any(|r| {
                    r.provider == b.source.provider
                        && b.source.source_id.as_deref() == Some(r.source_id.as_str())
                })
        })
    })
}

fn merge_sources_indexed(
    member_indices: &[usize],
    candidates: &[BuildingCandidate],
) -> Vec<DataSourceRef> {
    let mut seen = BTreeMap::new();
    for &idx in member_indices {
        let c = &candidates[idx];
        seen.entry(c.source.key())
            .or_insert_with(|| c.source.clone());
    }
    seen.into_values().collect()
}

fn fallback_height(
    member_indices: &[usize],
    candidates: &[BuildingCandidate],
    metres: f64,
) -> HeightResult {
    HeightResult {
        value: metres,
        method: HeightMethod::FallbackConstant,
        quality: DataQualityResult {
            level: DataQualityLevel::Default,
            issues: vec![
                DataQualityIssue::MissingHeight,
                DataQualityIssue::DefaultHeight,
            ],
            sources: merge_sources_indexed(member_indices, candidates),
            assumptions: vec![format!(
                "no provider stated a height; blanket {metres} m default applied during selection"
            )],
        },
    }
}

fn heights_conflict(a: f64, b: f64) -> bool {
    (a - b).abs() > HEIGHT_CONFLICT_ABS_M.max(HEIGHT_CONFLICT_REL * a.max(b))
}

fn with_issue(mut q: DataQualityResult, issue: DataQualityIssue) -> DataQualityResult {
    if !q.issues.contains(&issue) {
        q.issues.push(issue);
    }
    q
}

fn select_one(
    member_indices: &[usize],
    candidates: &[BuildingCandidate],
    footprints: &[MetricFootprint],
    options: &ConflateOptions,
    trust: &[String],
) -> (BuildingObstacle, Vec<SourceConflict>) {
    let mut conflicts = Vec::new();

    let (winner_idx, winner, _) = best_by(
        member_indices,
        candidates,
        |c| Some(c.footprint_quality.clone()),
        |q| q.level.rank() as i32,
        trust,
    )
    .expect("group has >= 1 candidate");

    let footprint_alts: Vec<&BuildingCandidate> = member_indices
        .iter()
        .copied()
        .filter(|&idx| idx != winner_idx)
        .filter(|&idx| {
            footprint_iou(&footprints[winner_idx], &footprints[idx]) < FOOTPRINT_AGREEMENT_IOU
        })
        .map(|idx| &candidates[idx])
        .collect();

    if !footprint_alts.is_empty() {
        conflicts.push(SourceConflict {
            field: ConflictField::Footprint,
            reason: format!(
                "footprints overlap by less than {FOOTPRINT_AGREEMENT_IOU}; kept the highest-quality geometry ({}) from {}",
                winner.footprint_quality.level.as_str(),
                winner.source.provider
            ),
            selected: winner.source.clone(),
            alternatives: footprint_alts
                .iter()
                .map(|c| ConflictAlternative {
                    source: c.source.clone(),
                    value: format!("{} footprint", c.footprint_quality.level.as_str()),
                })
                .collect(),
        });
    }

    let stated: Vec<&BuildingCandidate> = member_indices
        .iter()
        .map(|&idx| &candidates[idx])
        .filter(|c| c.height.is_some())
        .collect();
    let height_pick = best_by(
        member_indices,
        candidates,
        |c| c.height.clone(),
        |h| h.method.rank() as i32,
        trust,
    );
    let default_m = options
        .default_building_height_metres
        .unwrap_or(DEFAULT_BUILDING_HEIGHT_M);
    let (height_owner, mut height) = match height_pick {
        Some((_, owner, h)) => (owner, h),
        None => (
            winner,
            fallback_height(member_indices, candidates, default_m),
        ),
    };

    let height_alts: Vec<&&BuildingCandidate> = stated
        .iter()
        .filter(|c| {
            c.candidate_id != height_owner.candidate_id
                && heights_conflict(c.height.as_ref().unwrap().value, height.value)
        })
        .collect();

    if !height_alts.is_empty() {
        let best_rank = height.method.rank();
        let tied = height_alts
            .iter()
            .any(|c| c.height.as_ref().unwrap().method.rank() == best_rank);
        let reason = if tied {
            format!(
                "providers disagree at the same method rank ({}); resolved by provider trust order then candidate id, value NOT averaged",
                height.method.as_str()
            )
        } else {
            let others = height_alts
                .iter()
                .map(|c| c.height.as_ref().unwrap().method.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "kept the better-evidenced method {} over {}",
                height.method.as_str(),
                others
            )
        };
        conflicts.push(SourceConflict {
            field: ConflictField::Height,
            reason,
            selected: height_owner.source.clone(),
            alternatives: height_alts
                .iter()
                .map(|c| {
                    let h = c.height.as_ref().unwrap();
                    ConflictAlternative {
                        source: c.source.clone(),
                        value: format!("{} m ({})", h.value, h.method.as_str()),
                    }
                })
                .collect(),
        });
        height.quality = with_issue(height.quality, DataQualityIssue::ProviderConflict);
    }

    let roof_pick = best_by(
        member_indices,
        candidates,
        |c| c.roof.clone(),
        |r: &RoofResult| {
            (r.quality.level.rank() as i32) * 4
                + if !r.faces_3d.is_empty() { 2 } else { 0 }
                + if r.shape == RoofShape::Unknown { 0 } else { 1 }
        },
        trust,
    );
    let roof = roof_pick.map(|(_, roof_owner, mut r)| {
        // Keep surveyed 3D roof faces only when footprint, eaves height, and roof come from the same candidate.
        if roof_owner.candidate_id != winner.candidate_id
            || height_owner.candidate_id != winner.candidate_id
        {
            r.faces_3d.clear();
        }
        r
    });

    let base_height = height_owner.base_height;
    let roof_height = base_height + height.value;

    let building = BuildingObstacle {
        id: winner.candidate_id.clone(),
        footprint: winner.footprint.clone(),
        base_height,
        roof_height,
        height_quality: height.method.legacy_height_quality(),
        source: Source {
            provider: winner.source.provider.clone(),
            source_id: winner
                .source
                .source_id
                .clone()
                .unwrap_or_else(|| winner.candidate_id.clone()),
        },
        height_method: Some(height.method),
        quality: Some(BuildingQuality {
            footprint: winner.footprint_quality.clone(),
            height: height.quality.clone(),
            roof: roof.as_ref().map(|r| r.quality.clone()),
        }),
        roof,
        conflicts: if conflicts.is_empty() {
            None
        } else {
            Some(conflicts.clone())
        },
        merged_from: Some(merge_sources_indexed(member_indices, candidates)),
    };
    (building, conflicts)
}

pub fn conflate_buildings(
    origin: SceneOrigin,
    input: &[BuildingCandidate],
    options: &ConflateOptions,
) -> ConflateResult {
    let trust: Vec<String> = options.provider_trust.clone().unwrap_or_else(|| {
        DEFAULT_PROVIDER_TRUST
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    });

    let mut candidates = input.to_vec();
    candidates.sort_by(|a, b| a.candidate_id.cmp(&b.candidate_id));

    let footprints: Vec<MetricFootprint> = candidates
        .iter()
        .map(|c| to_metric_footprint(origin, &c.footprint))
        .collect();

    let mut index_by_source = BTreeMap::new();
    for (i, c) in candidates.iter().enumerate() {
        if c.source.source_id.is_some() {
            index_by_source.insert(c.source.key(), i);
        }
    }

    let mut sets = DisjointSet::new(candidates.len());
    let mut cross_reference_matches = 0usize;
    let mut geometry_matches = 0usize;

    for (i, c) in candidates.iter().enumerate() {
        for r in &c.cross_refs {
            let key = format!("{}:{}", r.provider, r.source_id);
            let Some(&j) = index_by_source.get(&key) else {
                continue;
            };
            if j == i || !may_merge_geometrically(c, &candidates[j]) {
                continue;
            }
            if sets.union(i, j) {
                cross_reference_matches += 1;
            }
        }
    }

    // 1D sweep-line over Easting bounding boxes (`min.e ..= max.e`) avoids O(N^2) pairwise checks
    // across disjoint city blocks while sorting surviving pairs in ascending `(i, j)` order so
    // union-find component roots and match counts remain bit-identical to exhaustive scan.
    let mut sweep_order: Vec<usize> = (0..candidates.len()).collect();
    sweep_order.sort_by(|&a, &b| {
        footprints[a]
            .min
            .e
            .total_cmp(&footprints[b].min.e)
            .then_with(|| a.cmp(&b))
    });

    let mut candidate_pairs: Vec<(usize, usize)> = Vec::new();
    for (pos_a, &ia) in sweep_order.iter().enumerate() {
        let fa = &footprints[ia];
        if !fa.max.e.is_finite() {
            continue;
        }
        for &ib in &sweep_order[(pos_a + 1)..] {
            let fb = &footprints[ib];
            if fb.min.e > fa.max.e {
                break;
            }
            if !may_merge_geometrically(&candidates[ia], &candidates[ib]) {
                continue;
            }
            if bounds_disjoint(fa, fb) {
                continue;
            }
            if centroid_distance_metres(fa, fb) > MAX_MERGE_CENTROID_M {
                continue;
            }
            candidate_pairs.push(if ia < ib { (ia, ib) } else { (ib, ia) });
        }
    }
    candidate_pairs.sort_unstable();

    for (i, j) in candidate_pairs {
        if sets.find(i) == sets.find(j) {
            continue;
        }
        if footprint_iou(&footprints[i], &footprints[j]) < MIN_MERGE_IOU {
            continue;
        }
        if sets.union(i, j) {
            geometry_matches += 1;
        }
    }

    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..candidates.len() {
        let root = sets.find(i);
        by_root.entry(root).or_default().push(i);
    }

    let mut buildings = Vec::with_capacity(by_root.len());
    let mut groups = Vec::with_capacity(by_root.len());
    let mut height_by_method = zero_height_by_method();
    let mut conflict_count = 0usize;
    let mut dedup_matches = 0usize;

    for (_, member_indices) in by_root {
        if member_indices.len() > 1 {
            dedup_matches += member_indices.len() - 1;
        }
        let (building, conflicts) =
            select_one(&member_indices, &candidates, &footprints, options, &trust);
        let members: Vec<BuildingCandidate> = member_indices
            .iter()
            .map(|&idx| candidates[idx].clone())
            .collect();
        let matched_by = if members.len() == 1 {
            MatchedBy::Single
        } else if tied_by_cross_ref(&members) {
            MatchedBy::CrossReference
        } else {
            MatchedBy::Geometry
        };
        let method_key = building
            .height_method
            .unwrap_or(HeightMethod::FallbackConstant)
            .as_str()
            .to_string();
        *height_by_method.entry(method_key).or_insert(0) += 1;
        conflict_count += conflicts.len();
        groups.push(CandidateGroup {
            id: building.id.clone(),
            members,
            matched_by,
        });
        buildings.push(building);
    }

    let building_count = buildings.len();
    ConflateResult {
        buildings,
        groups,
        metrics: ConflateMetrics {
            candidate_count: candidates.len(),
            building_count,
            dedup_matches,
            cross_reference_matches,
            geometry_matches,
            conflicts: conflict_count,
            height_by_method,
        },
    }
}
