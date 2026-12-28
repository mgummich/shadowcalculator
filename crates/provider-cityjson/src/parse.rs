//! CityJSON 1.1 LoD building boundary parser -> `BuildingCandidate[]`.
//! Deterministic over `CityObjects` keys, validates WGS84 CRS (`EPSG:4326` / `4979`),
//! applies quantisation `transform`, and preserves multi-dimensional provenance/assumptions.

use crate::geometry::{
    RawSurface, RealVertex, SurfaceGeometryType, extract_surfaces, read_transform,
    resolve_vertices, ring_area, ring_positions,
};
use opensun_data_model::{
    BuildingCandidate, DataQualityIssue, DataQualityLevel, DataSourceRef, Failure, Footprint,
    HeightMethod, HeightResult, OpenSunResult, Position, RoofResult, RoofShape, data_quality,
    is_roof_shape, parse_roof_shape_tag,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const PROVIDER: &str = "cityjson";

const DEFAULT_FLOOR_HEIGHT_M: f64 = 3.0;
/// Two ring/roof z-values within this tolerance (metres) are treated as coplanar in elevation.
pub const Z_TOLERANCE_M: f64 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CityJsonParseOptions {
    /// Metres per storey for `attributes.storeysAboveGround`. Default `3.0`.
    pub floor_height_metres: f64,
}

impl Default for CityJsonParseOptions {
    fn default() -> Self {
        Self {
            floor_height_metres: DEFAULT_FLOOR_HEIGHT_M,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CityJsonParseResult {
    pub candidates: Vec<BuildingCandidate>,
    pub failures: Vec<Failure>,
}

fn value_display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Leading integer of a CityJSON LoD value (`"2.2"` -> `Some(2)`, `"1.3"` -> `Some(1)`, `2` -> `Some(2)`).
/// Non-numeric or absent LoD returns `None`, which sorts below every `Some(n)`.
fn lod_level(lod: Option<&Value>) -> Option<i64> {
    let text = match lod {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(num)) => {
            let f = num.as_f64().filter(|n| n.is_finite())?;
            format!("{f}")
        }
        _ => return None,
    };
    let leading = text.trim().split('.').next()?;
    leading.parse::<i64>().ok()
}

fn validate_reference_system(reference_system: Option<&Value>) -> OpenSunResult<()> {
    let Some(val) = reference_system.filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let Some(raw) = val.as_str() else {
        return Err(Failure::malformed(
            "metadata.referenceSystem must be a string URI/URN",
        ));
    };
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Err(Failure::malformed("metadata.referenceSystem is blank"));
    }
    let is_wgs84_epsg = lower.contains("epsg")
        && (lower.ends_with("/4326")
            || lower.ends_with(":4326")
            || lower.ends_with("/4979")
            || lower.ends_with(":4979"));
    let is_ogc_crs84 = lower.contains("ogc") && (lower.ends_with("/crs84") || lower.ends_with(":crs84"));
    if is_wgs84_epsg || is_ogc_crs84 {
        return Ok(());
    }
    let code = raw.rsplit(['/', ':']).next().unwrap_or(raw);
    Err(Failure::unsupported(format!(
        "CityJSON referenceSystem EPSG:{code} ({raw}) is not supported; only geographic WGS84 (EPSG:4326/4979, OGC:CRS84) is. Reprojection is out of scope for provider-cityjson."
    )))
}

struct CityObjectRaw<'a> {
    obj_type: String,
    geometry: Option<&'a Vec<Value>>,
    attributes: Option<&'a Map<String, Value>>,
    children: Vec<String>,
    parents: Vec<String>,
}

fn read_string_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn read_city_object(v: &Value) -> Option<CityObjectRaw<'_>> {
    let obj = v.as_object()?;
    let obj_type = obj.get("type")?.as_str()?.to_string();
    Some(CityObjectRaw {
        obj_type,
        geometry: obj.get("geometry").and_then(Value::as_array),
        attributes: obj.get("attributes").and_then(Value::as_object),
        children: read_string_list(obj.get("children")),
        parents: read_string_list(obj.get("parents")),
    })
}

struct SelectedGeometry<'a> {
    geom_type: SurfaceGeometryType,
    lod: Option<&'a Value>,
    surfaces: Vec<RawSurface>,
}

fn select_geometry<'a>(
    geometry_list: Option<&'a Vec<Value>>,
    obj_id: &str,
) -> Result<Option<SelectedGeometry<'a>>, Failure> {
    let Some(list) = geometry_list else {
        return Ok(None);
    };
    if list.is_empty() {
        return Ok(None);
    }

    let mut indexed: Vec<(usize, &'a Value, Option<i64>)> = list
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let rank = g.as_object().and_then(|o| lod_level(o.get("lod")));
            (i, g, rank)
        })
        .collect();
    // Stable sort descending by leading LoD integer: ties preserve original array order ("first wins").
    indexed.sort_by_key(|a| std::cmp::Reverse(a.2));

    let (chosen_idx, chosen_val, _) = indexed[0];
    let Some(g) = chosen_val.as_object() else {
        return Err(Failure::malformed(format!(
            "{obj_id}: geometry[{chosen_idx}] is not an object"
        )));
    };

    let lod = g.get("lod");
    let raw_type = g.get("type");
    let geom_type = match raw_type.and_then(Value::as_str) {
        Some("Solid") => SurfaceGeometryType::Solid,
        Some("MultiSurface") => SurfaceGeometryType::MultiSurface,
        _ => {
            let type_str = raw_type
                .map(value_display)
                .unwrap_or_else(|| "undefined".to_string());
            let lod_str = lod
                .map(Value::to_string)
                .unwrap_or_else(|| "undefined".to_string());
            return Err(Failure::unsupported(format!(
                "{obj_id}: geometry type \"{type_str}\" (lod {lod_str}) is not supported; only Solid and MultiSurface are"
            )));
        }
    };

    let surfaces = extract_surfaces(geom_type, g.get("boundaries"), g.get("semantics"))?;
    Ok(Some(SelectedGeometry {
        geom_type,
        lod,
        surfaces,
    }))
}

#[derive(Debug, Clone, Copy)]
struct ZRange {
    min: f64,
    max: f64,
}

fn z_range(surfaces: &[RawSurface], vertices: &[RealVertex]) -> Option<ZRange> {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut any = false;
    for s in surfaces {
        for ring in &s.rings {
            for &idx in ring {
                if idx >= 0
                    && let Some(v) = vertices.get(idx as usize)
                {
                    any = true;
                    let z = v[2];
                    if z < min {
                        min = z;
                    }
                    if z > max {
                        max = z;
                    }
                }
            }
        }
    }
    any.then_some(ZRange { min, max })
}

fn surface_to_polygon_rings(
    surface: &RawSurface,
    vertices: &[RealVertex],
    at: &str,
) -> OpenSunResult<Vec<Vec<Position>>> {
    let mut rings = Vec::with_capacity(surface.rings.len());
    for (i, ring) in surface.rings.iter().enumerate() {
        rings.push(ring_positions(ring, vertices, &format!("{at}.ring[{i}]"))?);
    }
    Ok(rings)
}

struct DerivedFootprint {
    rings: Vec<Vec<Position>>,
    authoritative: bool,
}

fn derive_footprint(
    surfaces: &[RawSurface],
    vertices: &[RealVertex],
    min_z: f64,
    obj_id: &str,
) -> OpenSunResult<DerivedFootprint> {
    let pick_largest = |candidates: &[&RawSurface]| -> OpenSunResult<Vec<Vec<Position>>> {
        let mut best: Option<Vec<Vec<Position>>> = None;
        let mut best_area = -1.0_f64;
        for (i, surface) in candidates.iter().enumerate() {
            let rings =
                surface_to_polygon_rings(surface, vertices, &format!("{obj_id}.groundCandidate[{i}]"))?;
            let area = ring_area(&rings[0]);
            if area > best_area {
                best_area = area;
                best = Some(rings);
            }
        }
        best.ok_or_else(|| Failure::malformed(format!("{obj_id}: no ground ring could be derived")))
    };

    let tagged: Vec<&RawSurface> = surfaces
        .iter()
        .filter(|s| s.semantic_type.as_deref() == Some("GroundSurface"))
        .collect();
    if !tagged.is_empty() {
        return Ok(DerivedFootprint {
            rings: pick_largest(&tagged)?,
            authoritative: true,
        });
    }

    let near_ground: Vec<&RawSurface> = surfaces
        .iter()
        .filter(|s| {
            s.rings.iter().all(|ring| {
                ring.iter().all(|&idx| {
                    idx >= 0
                        && vertices
                            .get(idx as usize)
                            .is_some_and(|v| (v[2] - min_z).abs() <= Z_TOLERANCE_M)
                })
            })
        })
        .collect();
    if near_ground.is_empty() {
        return Err(Failure::malformed(format!(
            "{obj_id}: no ground surface could be derived (no GroundSurface semantics and nothing at the minimum z)"
        )));
    }
    Ok(DerivedFootprint {
        rings: pick_largest(&near_ground)?,
        authoritative: false,
    })
}

fn derive_height(
    attributes: Option<&Map<String, Value>>,
    min_z: f64,
    top_z: f64,
    lod_num: Option<i64>,
    source: &DataSourceRef,
    lod_assumption: &str,
    options: &CityJsonParseOptions,
) -> Option<HeightResult> {
    if let Some(measured) = attributes
        .and_then(|a| a.get("measuredHeight"))
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0)
    {
        return Some(HeightResult {
            value: measured,
            method: HeightMethod::ExplicitTag,
            quality: data_quality(
                HeightMethod::ExplicitTag.level(),
                source.clone(),
                Vec::new(),
                vec![lod_assumption.to_string()],
            ),
        });
    }

    let extent = top_z - min_z;
    if extent > 0.0 {
        let method = if lod_num.is_some_and(|n| n >= 2) {
            HeightMethod::AuthoritativeLod
        } else {
            HeightMethod::GeometryDerived
        };
        let mut assumptions = vec![
            lod_assumption.to_string(),
            format!(
                "absolute elevation observed: minZ={min_z:.2} m (baseHeight recorded as 0, ground-relative)"
            ),
        ];
        if method == HeightMethod::AuthoritativeLod {
            assumptions.push(
                "LoD >= 2 treated as a surveyed/cadastral 3D model: the document does not state how its geometry was obtained"
                    .to_string(),
            );
        }
        return Some(HeightResult {
            value: extent,
            method,
            quality: data_quality(method.level(), source.clone(), Vec::new(), assumptions),
        });
    }

    if let Some(storeys) = attributes
        .and_then(|a| a.get("storeysAboveGround"))
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0)
    {
        let floor = options.floor_height_metres;
        return Some(HeightResult {
            value: storeys * floor,
            method: HeightMethod::Levels,
            quality: data_quality(
                HeightMethod::Levels.level(),
                source.clone(),
                Vec::new(),
                vec![format!("{floor} m assumed per storey")],
            ),
        });
    }

    None
}

fn derive_roof(
    surfaces: &[RawSurface],
    vertices: &[RealVertex],
    min_z: f64,
    lod_num: Option<i64>,
    source: &DataSourceRef,
    height: Option<&HeightResult>,
    attributes: Option<&Map<String, Value>>,
) -> Option<RoofResult> {
    let roof_surfaces: Vec<RawSurface> = surfaces
        .iter()
        .filter(|s| s.semantic_type.as_deref() == Some("RoofSurface"))
        .cloned()
        .collect();
    if roof_surfaces.is_empty() {
        return None;
    }
    let range = z_range(&roof_surfaces, vertices)?;

    let flat = range.max - range.min <= Z_TOLERANCE_M;
    let shape = if flat {
        RoofShape::Flat
    } else {
        let tag = attributes
            .and_then(|a| a.get("roofType"))
            .and_then(Value::as_str)
            .map(|s| s.to_ascii_lowercase());
        match tag {
            Some(t) if is_roof_shape(&t) => parse_roof_shape_tag(&t),
            _ => RoofShape::Other,
        }
    };

    let ridge_above_ground = range.max - min_z;
    let ridge_height = height.and_then(|h| (ridge_above_ground > h.value).then_some(ridge_above_ground));
    let level = if lod_num.is_some_and(|n| n >= 2) {
        DataQualityLevel::Authoritative
    } else {
        DataQualityLevel::Derived
    };
    let issues = if matches!(shape, RoofShape::Other | RoofShape::Unknown) {
        vec![DataQualityIssue::UnknownRoof]
    } else {
        Vec::new()
    };

    Some(RoofResult {
        shape,
        ridge_height,
        quality: data_quality(level, source.clone(), issues, Vec::new()),
    })
}

fn resolve_parent_id(
    id: &str,
    obj: &CityObjectRaw<'_>,
    all: &BTreeMap<String, CityObjectRaw<'_>>,
) -> Option<String> {
    if let Some(parent_id) = obj.parents.first()
        && all.contains_key(parent_id)
    {
        return Some(parent_id.clone());
    }
    for (cand_id, cand) in all {
        if cand.obj_type == "Building" && cand.children.iter().any(|c| c == id) {
            return Some(cand_id.clone());
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn process_object(
    id: &str,
    obj: &CityObjectRaw<'_>,
    all: &BTreeMap<String, CityObjectRaw<'_>>,
    vertices: &[RealVertex],
    dataset: Option<&str>,
    doc_version: &str,
    options: &CityJsonParseOptions,
    out: &mut CityJsonParseResult,
) {
    let selected = match select_geometry(obj.geometry, id) {
        Ok(sel) => sel,
        Err(failure) => {
            out.failures.push(failure);
            return;
        }
    };
    let Some(selected) = selected else {
        if obj.children.is_empty() {
            out.failures
                .push(Failure::malformed(format!("{id}: no supported geometry")));
        }
        return;
    };

    let lod_str = selected
        .lod
        .map(Value::to_string)
        .unwrap_or_else(|| "undefined".to_string());
    let lod_num = lod_level(selected.lod);
    let geom_count = obj.geometry.map_or(0, Vec::len);
    let lod_assumption = format!(
        "selected LoD {lod_str} {} geometry (highest of {geom_count} available)",
        selected.geom_type.as_str()
    );

    // Validate every vertex index up front so an out-of-range index on any surface fails the record.
    for surface in &selected.surfaces {
        for ring in &surface.rings {
            for &idx in ring {
                if idx < 0 || (idx as usize) >= vertices.len() {
                    let upper = vertices.len().saturating_sub(1);
                    out.failures.push(Failure::malformed(format!(
                        "{id}: vertex index {idx} out of range (0..{upper})"
                    )));
                    return;
                }
            }
        }
    }

    let Some(range) = z_range(&selected.surfaces, vertices) else {
        out.failures
            .push(Failure::malformed(format!("{id}: geometry has no vertices")));
        return;
    };

    let footprint = match derive_footprint(&selected.surfaces, vertices, range.min, id) {
        Ok(fp) => fp,
        Err(failure) => {
            out.failures.push(failure);
            return;
        }
    };

    let mut is_part = false;
    let mut parent_id = None;
    if obj.obj_type == "BuildingPart" {
        let Some(pid) = resolve_parent_id(id, obj, all) else {
            out.failures.push(Failure::malformed(format!(
                "{id}: BuildingPart has no resolvable parent Building"
            )));
            return;
        };
        parent_id = Some(pid);
        is_part = true;
    }

    let source = DataSourceRef {
        provider: PROVIDER.to_string(),
        source_id: Some(id.to_string()),
        dataset: dataset.map(str::to_string),
        version: Some(doc_version.to_string()),
    };

    let non_roof_surfaces: Vec<RawSurface> = selected
        .surfaces
        .iter()
        .filter(|s| s.semantic_type.as_deref() != Some("RoofSurface"))
        .cloned()
        .collect();
    let non_roof_range = z_range(&non_roof_surfaces, vertices).unwrap_or(range);
    let height = derive_height(
        obj.attributes,
        range.min,
        non_roof_range.max,
        lod_num,
        &source,
        &lod_assumption,
        options,
    );
    let roof = derive_roof(
        &selected.surfaces,
        vertices,
        range.min,
        lod_num,
        &source,
        height.as_ref(),
        obj.attributes,
    );

    let part_children: Vec<String> = obj
        .children
        .iter()
        .filter(|child_id| {
            all.get(*child_id)
                .is_some_and(|c| c.obj_type == "BuildingPart")
        })
        .cloned()
        .collect();

    let mut fp_assumptions = vec![lod_assumption];
    if !footprint.authoritative {
        fp_assumptions.push(format!(
            "ground surface chosen by the lowest-z / largest-area rule: the document states no GroundSurface semantics for {id}, so a split-level base may be mis-picked"
        ));
    }
    if let Some(pid) = &parent_id {
        fp_assumptions.push(format!(
            "BuildingPart of {pid}: kept as its own obstacle, never merged with the parent"
        ));
    }
    if !part_children.is_empty() {
        fp_assumptions.push(format!(
            "has BuildingPart children ({}) modelled as separate obstacles: this envelope and its parts are both in the world model",
            part_children.join(", ")
        ));
    }

    let footprint_quality = data_quality(
        if footprint.authoritative {
            DataQualityLevel::Authoritative
        } else {
            DataQualityLevel::Derived
        },
        source.clone(),
        Vec::new(),
        fp_assumptions,
    );

    out.candidates.push(BuildingCandidate {
        candidate_id: format!("{PROVIDER}:{id}"),
        footprint: Footprint::Polygon(footprint.rings),
        footprint_quality,
        base_height: 0.0,
        height,
        roof,
        source,
        cross_refs: Vec::new(),
        is_part,
    });
}

/// Parse a CityJSON 1.1 document into `BuildingCandidate`s + per-object failures.
///
/// Returns `Err(Failure::MalformedInput)` when the document is not valid CityJSON structure,
/// or `Err(Failure::UnsupportedCapability)` when `metadata.referenceSystem` declares a
/// non-WGS84 CRS (anything other than `EPSG:4326` or `EPSG:4979`).
pub fn parse_cityjson(
    input: &Value,
    options: &CityJsonParseOptions,
) -> OpenSunResult<CityJsonParseResult> {
    let Some(obj) = input.as_object() else {
        return Err(Failure::malformed("input is not an object"));
    };
    if obj.get("type").and_then(Value::as_str) != Some("CityJSON") {
        let got = obj
            .get("type")
            .map(value_display)
            .unwrap_or_else(|| "undefined".to_string());
        return Err(Failure::malformed(format!(
            "document type is \"{got}\", expected \"CityJSON\""
        )));
    }
    let Some(doc_version) = obj.get("version").and_then(Value::as_str) else {
        return Err(Failure::malformed("document has no `version`"));
    };
    let Some(raw_vertices) = obj.get("vertices") else {
        return Err(Failure::malformed("document has no `vertices` array"));
    };
    if !raw_vertices.is_array() {
        return Err(Failure::malformed("document has no `vertices` array"));
    }
    let Some(raw_objects) = obj.get("CityObjects").and_then(Value::as_object) else {
        return Err(Failure::malformed("document has no `CityObjects` object"));
    };

    let metadata = match obj.get("metadata").filter(|v| !v.is_null()) {
        None => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => return Err(Failure::malformed("document `metadata` must be an object")),
    };
    validate_reference_system(metadata.and_then(|m| m.get("referenceSystem")))?;

    let transform = read_transform(obj.get("transform"))?;
    let vertices = resolve_vertices(raw_vertices, &transform)?;

    let dataset = metadata
        .and_then(|m| m.get("datasetTitle").or_else(|| m.get("identifier")))
        .and_then(Value::as_str);

    let mut out = CityJsonParseResult {
        candidates: Vec::new(),
        failures: Vec::new(),
    };

    // Sort raw keys first so malformed-entry failures and valid objects are emitted deterministically.
    let mut sorted_raw: Vec<(&String, &Value)> = raw_objects.iter().collect();
    sorted_raw.sort_by_key(|(a, _)| *a);

    let mut all = BTreeMap::new();
    for (id, val) in sorted_raw {
        if let Some(co) = read_city_object(val) {
            all.insert(id.clone(), co);
        } else {
            out.failures.push(Failure::malformed_with_source(
                format!("{id}: CityObject must be an object with a string `type`"),
                id.clone(),
            ));
        }
    }

    for (id, co) in &all {
        if co.obj_type != "Building" && co.obj_type != "BuildingPart" {
            continue;
        }
        process_object(
            id,
            co,
            &all,
            &vertices,
            dataset,
            doc_version,
            options,
            &mut out,
        );
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn box_doc() -> Value {
        json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "box-1": {
                    "type": "Building",
                    "geometry": [
                        {
                            "type": "Solid",
                            "lod": "1.2",
                            "boundaries": [
                                [
                                    [[0, 1, 2, 3]],
                                    [[4, 5, 6, 7]],
                                    [[0, 1, 5, 4]],
                                    [[1, 2, 6, 5]],
                                    [[2, 3, 7, 6]],
                                    [[3, 0, 4, 7]]
                                ]
                            ]
                        }
                    ]
                }
            },
            "vertices": [
                [0, 0, 0],
                [1, 0, 0],
                [1, 1, 0],
                [0, 1, 0],
                [0, 0, 5],
                [1, 0, 5],
                [1, 1, 5],
                [0, 1, 5]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        })
    }

    fn pitched_roof_doc() -> Value {
        json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "pitched-1": {
                    "type": "Building",
                    "attributes": { "roofType": "gabled" },
                    "geometry": [
                        {
                            "type": "Solid",
                            "lod": "2.2",
                            "boundaries": [
                                [
                                    [[0, 1, 2, 3]],
                                    [[0, 1, 5, 4]],
                                    [[1, 2, 6, 5]],
                                    [[2, 3, 7, 6]],
                                    [[3, 0, 4, 7]],
                                    [[4, 5, 9, 8]],
                                    [[6, 7, 8, 9]]
                                ]
                            ],
                            "semantics": {
                                "surfaces": [
                                    { "type": "GroundSurface" },
                                    { "type": "WallSurface" },
                                    { "type": "RoofSurface" }
                                ],
                                "values": [[0, 1, 1, 1, 1, 2, 2]]
                            }
                        }
                    ]
                }
            },
            "vertices": [
                [0, 0, 0],
                [1, 0, 0],
                [1, 1, 0],
                [0, 1, 0],
                [0, 0, 3],
                [1, 0, 3],
                [1, 1, 3],
                [0, 1, 3],
                [1, 0.5, 5],
                [0, 0.5, 5]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        })
    }

    fn building_part_doc() -> Value {
        json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "parent": { "type": "Building", "children": ["part-a"] },
                "part-a": {
                    "type": "BuildingPart",
                    "parents": ["parent"],
                    "attributes": { "measuredHeight": 6 },
                    "geometry": [
                        {
                            "type": "MultiSurface",
                            "lod": "1",
                            "boundaries": [[[0, 1, 2, 3]]]
                        }
                    ]
                }
            },
            "vertices": [
                [0, 0, 0],
                [1, 0, 0],
                [1, 1, 0],
                [0, 1, 0]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        })
    }

    fn multi_building_doc() -> Value {
        json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "b-2": {
                    "type": "Building",
                    "attributes": { "measuredHeight": 4 },
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[4, 5, 6, 7]]] }]
                },
                "b-1": {
                    "type": "Building",
                    "attributes": { "measuredHeight": 4 },
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1, 2, 3]]] }]
                },
                "road-1": {
                    "type": "Road",
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1, 4, 5]]] }]
                }
            },
            "vertices": [
                [0, 0, 0],
                [1, 0, 0],
                [1, 1, 0],
                [0, 1, 0],
                [2, 0, 0],
                [3, 0, 0],
                [3, 1, 0],
                [2, 1, 0]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        })
    }

    fn invalid_geometry_doc() -> Value {
        json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "bad-index": {
                    "type": "Building",
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1, 2, 99]]] }]
                },
                "bad-ring": {
                    "type": "Building",
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1]]] }]
                },
                "good": {
                    "type": "Building",
                    "attributes": { "measuredHeight": 5 },
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1, 2, 3]]] }]
                }
            },
            "vertices": [
                [0, 0, 0],
                [1, 0, 0],
                [1, 1, 0],
                [0, 1, 0]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        })
    }

    fn transform_doc() -> Value {
        json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "shifted": {
                    "type": "Building",
                    "attributes": { "measuredHeight": 4 },
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1, 2, 3]]] }]
                }
            },
            "vertices": [
                [0, 0, 0],
                [100, 0, 0],
                [100, 100, 0],
                [0, 100, 0]
            ],
            "transform": { "scale": [0.0001, 0.0001, 1.0], "translate": [13.5, 52.25, 0.0] }
        })
    }

    fn absolute_elevation_doc() -> Value {
        json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "high-1": {
                    "type": "Building",
                    "geometry": [{
                        "type": "Solid",
                        "lod": "1",
                        "boundaries": [[
                            [[0, 1, 2, 3]],
                            [[4, 5, 6, 7]],
                            [[0, 1, 5, 4]],
                            [[1, 2, 6, 5]],
                            [[2, 3, 7, 6]],
                            [[3, 0, 4, 7]]
                        ]]
                    }]
                }
            },
            "vertices": [
                [0, 0, 500],
                [1, 0, 500],
                [1, 1, 500],
                [0, 1, 500],
                [0, 0, 504],
                [1, 0, 504],
                [1, 1, 504],
                [0, 1, 504]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        })
    }

    fn unsupported_crs_doc() -> Value {
        json!({
            "type": "CityJSON",
            "version": "1.1",
            "metadata": { "referenceSystem": "https://www.opengis.net/def/crs/EPSG/0/7415" },
            "CityObjects": {
                "b-1": {
                    "type": "Building",
                    "attributes": { "measuredHeight": 4 },
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1, 2, 3]]] }]
                }
            },
            "vertices": [
                [0, 0, 0],
                [1, 0, 0],
                [1, 1, 0],
                [0, 1, 0]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        })
    }

    #[test]
    fn box_lod1_solid_without_semantics_derives_footprint_and_height() {
        let r = parse_cityjson(&box_doc(), &CityJsonParseOptions::default()).unwrap();
        assert!(r.failures.is_empty());
        assert_eq!(r.candidates.len(), 1);
        let c = &r.candidates[0];
        assert_eq!(c.candidate_id, "cityjson:box-1");
        assert_eq!(
            c.footprint,
            Footprint::Polygon(vec![vec![
                vec![0.0, 0.0],
                vec![0.001, 0.0],
                vec![0.001, 0.001],
                vec![0.0, 0.001],
                vec![0.0, 0.0],
            ]])
        );
        assert_eq!(c.base_height, 0.0);
        let h = c.height.as_ref().unwrap();
        assert_eq!(h.value, 5.0);
        assert_eq!(h.method, HeightMethod::GeometryDerived);
        assert_eq!(c.footprint_quality.level, DataQualityLevel::Derived);
        assert!(
            c.footprint_quality
                .assumptions
                .iter()
                .any(|a| a.contains("lowest-z / largest-area rule"))
        );
        assert!(c.roof.is_none());
    }

    #[test]
    fn pitched_roof_lod2_solid_with_semantics_reports_eaves_and_ridge() {
        let r = parse_cityjson(&pitched_roof_doc(), &CityJsonParseOptions::default()).unwrap();
        assert!(r.failures.is_empty());
        let c = &r.candidates[0];
        let h = c.height.as_ref().unwrap();
        assert_eq!(h.method, HeightMethod::AuthoritativeLod);
        assert_eq!(h.value, 3.0);
        assert_eq!(c.footprint_quality.level, DataQualityLevel::Authoritative);
        assert!(
            !c.footprint_quality
                .assumptions
                .iter()
                .any(|a| a.contains("lowest-z / largest-area rule"))
        );

        let roof = c.roof.as_ref().unwrap();
        assert_eq!(roof.shape, RoofShape::Gabled);
        assert_eq!(roof.ridge_height, Some(5.0));
        assert!(roof.ridge_height.unwrap() > h.value);
        assert_eq!(roof.quality.level, DataQualityLevel::Authoritative);

        // Flat RoofSurface at eaves elevation -> RoofShape::Flat, no ridge_height, no UnknownRoof issue
        let flat_roof_doc = json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "flat-1": {
                    "type": "Building",
                    "geometry": [{
                        "type": "Solid",
                        "lod": "2.0",
                        "boundaries": [[
                            [[0, 1, 2, 3]],
                            [[4, 5, 6, 7]],
                            [[0, 1, 5, 4]],
                            [[1, 2, 6, 5]],
                            [[2, 3, 7, 6]],
                            [[3, 0, 4, 7]]
                        ]],
                        "semantics": {
                            "surfaces": [
                                { "type": "GroundSurface" },
                                { "type": "RoofSurface" },
                                { "type": "WallSurface" }
                            ],
                            "values": [[0, 1, 2, 2, 2, 2]]
                        }
                    }]
                }
            },
            "vertices": [
                [0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0],
                [0, 0, 5], [1, 0, 5], [1, 1, 5], [0, 1, 5]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        });
        let r_flat = parse_cityjson(&flat_roof_doc, &CityJsonParseOptions::default()).unwrap();
        let flat_roof = r_flat.candidates[0].roof.as_ref().unwrap();
        assert_eq!(flat_roof.shape, RoofShape::Flat);
        assert_eq!(flat_roof.ridge_height, None);
        assert!(flat_roof.quality.issues.is_empty());
    }

    #[test]
    fn building_parts_and_parent_envelope_assumptions() {
        let r = parse_cityjson(&building_part_doc(), &CityJsonParseOptions::default()).unwrap();
        assert!(r.failures.is_empty());
        assert_eq!(r.candidates.len(), 1);
        let c = &r.candidates[0];
        assert_eq!(c.candidate_id, "cityjson:part-a");
        assert!(c.is_part);
        assert_eq!(c.height.as_ref().unwrap().method, HeightMethod::ExplicitTag);
        assert_eq!(c.height.as_ref().unwrap().value, 6.0);
        assert!(
            c.footprint_quality
                .assumptions
                .iter()
                .any(|a| a.contains("BuildingPart of parent"))
        );

        // Building with BOTH own geometry and BuildingPart children emits both with cross-assumptions
        let both_doc = json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "parent": {
                    "type": "Building",
                    "children": ["part-a"],
                    "geometry": [{ "type": "Solid", "lod": "1", "boundaries": [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]] }]
                },
                "part-a": {
                    "type": "BuildingPart",
                    "parents": ["parent"],
                    "geometry": [{ "type": "Solid", "lod": "2", "boundaries": [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]] }]
                }
            },
            "vertices": [
                [0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0],
                [0, 0, 4], [1, 0, 4], [1, 1, 4], [0, 1, 4]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        });
        let r_both = parse_cityjson(&both_doc, &CityJsonParseOptions::default()).unwrap();
        assert_eq!(r_both.candidates.len(), 2);
        let parent = r_both
            .candidates
            .iter()
            .find(|c| c.candidate_id == "cityjson:parent")
            .unwrap();
        let part = r_both
            .candidates
            .iter()
            .find(|c| c.candidate_id == "cityjson:part-a")
            .unwrap();
        assert!(
            parent
                .footprint_quality
                .assumptions
                .iter()
                .any(|a| a.contains("BuildingPart children (part-a)"))
        );
        assert!(
            part.footprint_quality
                .assumptions
                .iter()
                .any(|a| a.contains("BuildingPart of parent"))
        );
        assert_eq!(
            parent.height.as_ref().unwrap().method,
            HeightMethod::GeometryDerived
        );
        assert_eq!(
            part.height.as_ref().unwrap().method,
            HeightMethod::AuthoritativeLod
        );

        // Orphan BuildingPart with no resolvable parent is rejected
        let orphan_doc = json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "orphan": {
                    "type": "BuildingPart",
                    "parents": ["missing-parent"],
                    "attributes": { "measuredHeight": 5 },
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1, 2, 3]]] }]
                }
            },
            "vertices": [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0]],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        });
        let r_orphan = parse_cityjson(&orphan_doc, &CityJsonParseOptions::default()).unwrap();
        assert!(r_orphan.candidates.is_empty());
        assert_eq!(r_orphan.failures.len(), 1);
        assert!(r_orphan.failures[0].detail().contains("no resolvable parent"));
    }

    #[test]
    fn multi_building_deterministic_order_and_invalid_geometry_isolation() {
        let r = parse_cityjson(&multi_building_doc(), &CityJsonParseOptions::default()).unwrap();
        assert!(r.failures.is_empty());
        // Sorted deterministically by CityObjects key: b-1 before b-2, road-1 skipped silently
        let ids: Vec<&str> = r
            .candidates
            .iter()
            .map(|c| c.candidate_id.as_str())
            .collect();
        assert_eq!(ids, vec!["cityjson:b-1", "cityjson:b-2"]);

        let inv =
            parse_cityjson(&invalid_geometry_doc(), &CityJsonParseOptions::default()).unwrap();
        assert_eq!(inv.candidates.len(), 1);
        assert_eq!(inv.candidates[0].candidate_id, "cityjson:good");
        assert_eq!(inv.failures.len(), 2);
        assert!(inv.failures.iter().any(|f| f.detail().contains("99")));
        assert!(inv.failures.iter().any(|f| f.detail().contains(">= 3")));
    }

    #[test]
    fn transform_absolute_elevation_lod_survey_assumption_and_storeys() {
        let r_tf = parse_cityjson(&transform_doc(), &CityJsonParseOptions::default()).unwrap();
        assert!(r_tf.failures.is_empty());
        assert_eq!(
            r_tf.candidates[0].footprint,
            Footprint::Polygon(vec![vec![
                vec![13.5, 52.25],
                vec![13.51, 52.25],
                vec![13.51, 52.26],
                vec![13.5, 52.26],
                vec![13.5, 52.25],
            ]])
        );

        let r_abs =
            parse_cityjson(&absolute_elevation_doc(), &CityJsonParseOptions::default()).unwrap();
        let c_abs = &r_abs.candidates[0];
        assert_eq!(c_abs.base_height, 0.0);
        assert_eq!(c_abs.height.as_ref().unwrap().value, 4.0);
        assert!(
            c_abs
                .height
                .as_ref()
                .unwrap()
                .quality
                .assumptions
                .iter()
                .any(|a| a.contains("minZ=500.00"))
        );

        // LoD >= 2 states survey assumption; LoD 1 does not
        let cube = |lod: &str| {
            json!({
                "type": "CityJSON",
                "version": "1.1",
                "CityObjects": {
                    "box-1": {
                        "type": "Building",
                        "geometry": [{
                            "type": "Solid",
                            "lod": lod,
                            "boundaries": [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]]
                        }]
                    }
                },
                "vertices": [
                    [0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0],
                    [0, 0, 5], [1, 0, 5], [1, 1, 5], [0, 1, 5]
                ],
                "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
            })
        };

        let r2 = parse_cityjson(&cube("2"), &CityJsonParseOptions::default()).unwrap();
        let h2 = r2.candidates[0].height.as_ref().unwrap();
        assert_eq!(h2.method, HeightMethod::AuthoritativeLod);
        assert_eq!(h2.quality.level, DataQualityLevel::Authoritative);
        assert!(
            h2.quality
                .assumptions
                .iter()
                .any(|a| a.contains("the document does not state how its geometry was obtained"))
        );

        let r1 = parse_cityjson(&cube("1"), &CityJsonParseOptions::default()).unwrap();
        let h1 = r1.candidates[0].height.as_ref().unwrap();
        assert_eq!(h1.method, HeightMethod::GeometryDerived);
        assert_eq!(h1.quality.level, DataQualityLevel::Derived);
        assert!(
            !h1.quality
                .assumptions
                .iter()
                .any(|a| a.contains("surveyed/cadastral"))
        );

        // storeysAboveGround fallback when geometry is planar (extent == 0) and no measuredHeight
        let storeys_doc = json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "flat-fp": {
                    "type": "Building",
                    "attributes": { "storeysAboveGround": 4 },
                    "geometry": [{ "type": "MultiSurface", "lod": "0", "boundaries": [[[0, 1, 2, 3]]] }]
                }
            },
            "vertices": [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0]],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        });
        let r_st = parse_cityjson(
            &storeys_doc,
            &CityJsonParseOptions {
                floor_height_metres: 3.5,
            },
        )
        .unwrap();
        let h_st = r_st.candidates[0].height.as_ref().unwrap();
        assert_eq!(h_st.method, HeightMethod::Levels);
        assert_eq!(h_st.value, 14.0);
    }

    #[test]
    fn highest_lod_stable_selection_and_unsupported_geometries() {
        // Stable tie-breaking: "2.0" appears before "2.2" (both leading integer 2), so "2.0" wins;
        // both beat "1.3".
        let multi_lod_doc = json!({
            "type": "CityJSON",
            "version": "1.1",
            "CityObjects": {
                "b": {
                    "type": "Building",
                    "geometry": [
                        { "type": "MultiSurface", "lod": "1.3", "boundaries": [[[0, 1, 2, 3]]] },
                        { "type": "Solid", "lod": "2.0", "boundaries": [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]] },
                        { "type": "Solid", "lod": "2.2", "boundaries": [[[[0, 1, 2, 3]], [[8, 9, 10, 11]]]] }
                    ]
                },
                "unsup-comp": {
                    "type": "Building",
                    "geometry": [
                        { "type": "CompositeSolid", "lod": "2", "boundaries": [] }
                    ]
                },
                "unsup-multi": {
                    "type": "Building",
                    "geometry": [
                        { "type": "MultiSolid", "lod": "2", "boundaries": [] }
                    ]
                },
                "unsup-inst": {
                    "type": "Building",
                    "geometry": [
                        { "type": "GeometryInstance", "lod": "2", "boundaries": [] }
                    ]
                }
            },
            "vertices": [
                [0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0],
                [0, 0, 6], [1, 0, 6], [1, 1, 6], [0, 1, 6],
                [0, 0, 9], [1, 0, 9], [1, 1, 9], [0, 1, 9]
            ],
            "transform": { "scale": [0.001, 0.001, 1.0], "translate": [0.0, 0.0, 0.0] }
        });
        let r = parse_cityjson(&multi_lod_doc, &CityJsonParseOptions::default()).unwrap();
        assert_eq!(r.candidates.len(), 1);
        assert_eq!(r.candidates[0].height.as_ref().unwrap().value, 6.0);
        assert_eq!(r.failures.len(), 3);
        assert!(
            r.failures
                .iter()
                .all(|f| f.kind_str() == "unsupported-capability")
        );
        for expected in ["CompositeSolid", "MultiSolid", "GeometryInstance"] {
            assert!(r.failures.iter().any(|f| f.detail().contains(expected)));
        }
    }

    #[test]
    fn crs_policy_and_non_cityjson_inputs() {
        let err =
            parse_cityjson(&unsupported_crs_doc(), &CityJsonParseOptions::default()).unwrap_err();
        assert_eq!(err.kind_str(), "unsupported-capability");
        assert!(err.detail().contains("7415"));

        // EPSG:4326, EPSG:4979, and OGC CRS84 are accepted
        for crs in [
            "https://www.opengis.net/def/crs/EPSG/0/4326",
            "https://www.opengis.net/def/crs/EPSG/0/4979",
            "http://www.opengis.net/def/crs/OGC/1.3/CRS84",
        ] {
            let mut doc = box_doc();
            doc.as_object_mut().unwrap().insert(
                "metadata".to_string(),
                json!({ "referenceSystem": crs }),
            );
            assert!(parse_cityjson(&doc, &CityJsonParseOptions::default()).is_ok());
        }

        // Non-EPSG authority with trailing 4326 must be rejected as unsupported-capability
        let mut fake_epsg = box_doc();
        fake_epsg.as_object_mut().unwrap().insert(
            "metadata".to_string(),
            json!({ "referenceSystem": "https://example.org/crs/CUSTOM/0/4326" }),
        );
        assert_eq!(
            parse_cityjson(&fake_epsg, &CityJsonParseOptions::default())
                .unwrap_err()
                .kind_str(),
            "unsupported-capability"
        );

        // Non-string referenceSystem and malformed transform must fail as malformed-input
        let mut bad_ref_type = box_doc();
        bad_ref_type.as_object_mut().unwrap().insert(
            "metadata".to_string(),
            json!({ "referenceSystem": 4326 }),
        );
        assert_eq!(
            parse_cityjson(&bad_ref_type, &CityJsonParseOptions::default())
                .unwrap_err()
                .kind_str(),
            "malformed-input"
        );

        for bad_tf in [
            json!("not-an-object"),
            json!({ "scale": [0.0, 1.0, 1.0], "translate": [0.0, 0.0, 0.0] }),
            json!({ "scale": [-1.0, 1.0, 1.0] }),
            json!({ "translate": [1.0, 2.0] }),
        ] {
            let mut bad_tf_doc = box_doc();
            bad_tf_doc
                .as_object_mut()
                .unwrap()
                .insert("transform".to_string(), bad_tf);
            assert_eq!(
                parse_cityjson(&bad_tf_doc, &CityJsonParseOptions::default())
                    .unwrap_err()
                    .kind_str(),
                "malformed-input"
            );
        }

        // Malformed CityObject entry is recorded as a structured failure while valid siblings succeed
        let mut mixed_co = box_doc();
        mixed_co["CityObjects"]
            .as_object_mut()
            .unwrap()
            .insert("broken-entry".to_string(), json!("not-a-city-object"));
        let mixed_res = parse_cityjson(&mixed_co, &CityJsonParseOptions::default()).unwrap();
        assert_eq!(mixed_res.candidates.len(), 1);
        assert_eq!(mixed_res.failures.len(), 1);
        assert_eq!(mixed_res.failures[0].kind_str(), "malformed-input");

        for bad in [
            json!({ "foo": 1 }),
            Value::Null,
            json!({ "type": "GeoJSON" }),
            json!({ "type": "CityJSON" }),
            json!({ "type": "CityJSON", "version": "1.1" }),
        ] {
            let err = parse_cityjson(&bad, &CityJsonParseOptions::default()).unwrap_err();
            assert_eq!(err.kind_str(), "malformed-input");
        }
    }
}
