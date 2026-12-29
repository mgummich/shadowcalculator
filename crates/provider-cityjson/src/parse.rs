//! CityJSON 1.1 LoD building boundary parser -> `BuildingCandidate[]`.
//! Deterministic over `CityObjects` keys, validates or reprojects CRS (`EPSG:4326` / `4979`,
//! `OGC:CRS84`, `EPSG:25828..=25838`, `EPSG:32601..=32660`, `EPSG:32701..=32760`),
//! applies quantisation `transform`, and preserves multi-dimensional provenance/assumptions.

use crate::crs::{CrsSpec, parse_reference_system, utm_to_lon_lat};
use crate::geometry::{
    RawSurface, RealVertex, SurfaceGeometryType, extract_surfaces, read_transform,
    resolve_vertices, ring_area, ring_positions, ring_positions_3d,
};
use opensun_data_model::{
    BuildingCandidate, DataQualityIssue, DataQualityLevel, DataSourceRef, Failure, Footprint,
    HeightMethod, HeightResult, OpenSunResult, Position, RoofResult, RoofShape, data_quality,
    is_roof_shape, json_value_display, parse_roof_shape_tag,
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

fn leading_lod(text: &str) -> Option<i64> {
    text.trim().split('.').next()?.parse::<i64>().ok()
}

/// Leading integer of a CityJSON LoD value (`"2.2"` -> `Some(2)`, `"1.3"` -> `Some(1)`, `2` -> `Some(2)`).
/// Non-numeric or absent LoD returns `None`, which sorts below every `Some(n)`.
fn lod_level(lod: Option<&Value>) -> Option<i64> {
    match lod {
        Some(Value::String(s)) => leading_lod(s),
        Some(Value::Number(num)) => {
            let f = num.as_f64().filter(|n| n.is_finite())?;
            leading_lod(&format!("{f}"))
        }
        _ => None,
    }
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
                .map(json_value_display)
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

fn z_range<'a>(
    surfaces: impl IntoIterator<Item = &'a RawSurface>,
    vertices: &[RealVertex],
) -> Option<ZRange> {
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
            let rings = surface_to_polygon_rings(
                surface,
                vertices,
                &format!("{obj_id}.groundCandidate[{i}]"),
            )?;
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
    let extent = top_z - min_z;
    if lod_num.is_some_and(|n| n >= 2) && extent > 0.0 {
        let assumptions = vec![
            lod_assumption.to_string(),
            format!(
                "absolute elevation observed: minZ={min_z:.2} m (baseHeight recorded as 0, ground-relative)"
            ),
            "LoD >= 2 treated as a surveyed/cadastral 3D model: the document does not state how its geometry was obtained"
                .to_string(),
        ];
        return Some(HeightResult {
            value: extent,
            method: HeightMethod::AuthoritativeLod,
            quality: data_quality(
                HeightMethod::AuthoritativeLod.level(),
                source.clone(),
                Vec::new(),
                assumptions,
            ),
        });
    }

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

    if extent > 0.0 {
        let assumptions = vec![
            lod_assumption.to_string(),
            format!(
                "absolute elevation observed: minZ={min_z:.2} m (baseHeight recorded as 0, ground-relative)"
            ),
        ];
        return Some(HeightResult {
            value: extent,
            method: HeightMethod::GeometryDerived,
            quality: data_quality(
                HeightMethod::GeometryDerived.level(),
                source.clone(),
                Vec::new(),
                assumptions,
            ),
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

fn surface_to_polygon_rings_3d(
    surface: &RawSurface,
    vertices: &[RealVertex],
    min_z: f64,
    at: &str,
) -> OpenSunResult<Vec<Vec<Position>>> {
    let mut rings = Vec::with_capacity(surface.rings.len());
    for (i, ring) in surface.rings.iter().enumerate() {
        rings.push(ring_positions_3d(
            ring,
            vertices,
            min_z,
            &format!("{at}.ring[{i}]"),
        )?);
    }
    Ok(rings)
}

struct RoofDeriveInput<'a> {
    surfaces: &'a [RawSurface],
    vertices: &'a [RealVertex],
    min_z: f64,
    lod_num: Option<i64>,
    source: &'a DataSourceRef,
    height: Option<&'a HeightResult>,
    attributes: Option<&'a Map<String, Value>>,
    obj_id: &'a str,
}

fn derive_roof(input: RoofDeriveInput<'_>) -> OpenSunResult<Option<RoofResult>> {
    let roof_surfaces: Vec<&RawSurface> = input
        .surfaces
        .iter()
        .filter(|s| s.semantic_type.as_deref() == Some("RoofSurface"))
        .collect();
    if roof_surfaces.is_empty() {
        return Ok(None);
    }
    let Some(range) = z_range(roof_surfaces.iter().copied(), input.vertices) else {
        return Ok(None);
    };

    let flat = range.max - range.min <= Z_TOLERANCE_M;
    let shape = if flat {
        RoofShape::Flat
    } else {
        let tag = input
            .attributes
            .and_then(|a| a.get("roofType"))
            .and_then(Value::as_str)
            .map(|s| s.to_ascii_lowercase());
        match tag {
            Some(t) if is_roof_shape(&t) => parse_roof_shape_tag(&t),
            _ => RoofShape::Other,
        }
    };

    let is_lod2_or_higher = input.lod_num.is_some_and(|n| n >= 2);
    let ridge_above_ground = range.max - input.min_z;
    let ridge_height = input
        .height
        .and_then(|h| (ridge_above_ground > h.value).then_some(ridge_above_ground));
    let faces_3d = if is_lod2_or_higher && !flat && ridge_height.is_some() {
        let mut faces = Vec::with_capacity(roof_surfaces.len());
        for (i, &surface) in roof_surfaces.iter().enumerate() {
            faces.push(surface_to_polygon_rings_3d(
                surface,
                input.vertices,
                input.min_z,
                &format!("{}.roofSurface[{i}]", input.obj_id),
            )?);
        }
        faces
    } else {
        Vec::new()
    };

    let level = if is_lod2_or_higher {
        DataQualityLevel::Authoritative
    } else {
        DataQualityLevel::Derived
    };
    let issues = if matches!(shape, RoofShape::Other | RoofShape::Unknown) {
        vec![DataQualityIssue::UnknownRoof]
    } else {
        Vec::new()
    };
    let mut assumptions = Vec::new();
    if faces_3d.iter().any(|rings| rings.len() > 1) {
        assumptions.push(
            "3D RoofSurface contains interior hole ring(s): roof mesh triangulates outer boundary rings only (interior roof openings treated as opaque)"
                .to_string(),
        );
    }

    Ok(Some(RoofResult {
        shape,
        ridge_height,
        quality: data_quality(level, input.source.clone(), issues, assumptions),
        faces_3d,
    }))
}

fn resolve_parent_id(
    id: &str,
    obj: &CityObjectRaw<'_>,
    all: &BTreeMap<String, CityObjectRaw<'_>>,
    parent_by_child: &BTreeMap<&str, &str>,
) -> Option<String> {
    if let Some(parent_id) = obj.parents.first()
        && all.contains_key(parent_id)
    {
        return Some(parent_id.clone());
    }
    parent_by_child.get(id).map(|s| (*s).to_string())
}

struct DocParseContext<'a> {
    all: &'a BTreeMap<String, CityObjectRaw<'a>>,
    parent_by_child: &'a BTreeMap<&'a str, &'a str>,
    vertices: &'a [RealVertex],
    crs: CrsSpec,
    dataset: Option<&'a str>,
    doc_version: &'a str,
    options: &'a CityJsonParseOptions,
}

fn process_object(
    id: &str,
    obj: &CityObjectRaw<'_>,
    doc: &DocParseContext<'_>,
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
                if idx < 0 || (idx as usize) >= doc.vertices.len() {
                    let upper = doc.vertices.len().saturating_sub(1);
                    out.failures.push(Failure::malformed(format!(
                        "{id}: vertex index {idx} out of range (0..{upper})"
                    )));
                    return;
                }
            }
        }
    }

    let Some(range) = z_range(&selected.surfaces, doc.vertices) else {
        out.failures.push(Failure::malformed(format!(
            "{id}: geometry has no vertices"
        )));
        return;
    };

    let footprint = match derive_footprint(&selected.surfaces, doc.vertices, range.min, id) {
        Ok(fp) => fp,
        Err(failure) => {
            out.failures.push(failure);
            return;
        }
    };

    let mut is_part = false;
    let mut parent_id = None;
    if obj.obj_type == "BuildingPart" {
        let Some(pid) = resolve_parent_id(id, obj, doc.all, doc.parent_by_child) else {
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
        dataset: doc.dataset.map(str::to_string),
        version: Some(doc.doc_version.to_string()),
    };

    let non_roof_range = z_range(
        selected
            .surfaces
            .iter()
            .filter(|s| s.semantic_type.as_deref() != Some("RoofSurface")),
        doc.vertices,
    )
    .unwrap_or(range);
    let height = derive_height(
        obj.attributes,
        range.min,
        non_roof_range.max,
        lod_num,
        &source,
        &lod_assumption,
        doc.options,
    );
    let roof = match derive_roof(RoofDeriveInput {
        surfaces: &selected.surfaces,
        vertices: doc.vertices,
        min_z: range.min,
        lod_num,
        source: &source,
        height: height.as_ref(),
        attributes: obj.attributes,
        obj_id: id,
    }) {
        Ok(roof) => roof,
        Err(failure) => {
            out.failures.push(failure);
            return;
        }
    };

    let part_children: Vec<String> = obj
        .children
        .iter()
        .filter(|child_id| {
            doc.all
                .get(*child_id)
                .is_some_and(|c| c.obj_type == "BuildingPart")
        })
        .cloned()
        .collect();

    let mut fp_assumptions = vec![lod_assumption];
    if let Some(crs_assumption) = doc.crs.reprojection_assumption() {
        fp_assumptions.push(crs_assumption);
    }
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
/// Returns `Err(Failure::MalformedInput)` when the document is not valid CityJSON structure
/// or contains out-of-range UTM vertices, or `Err(Failure::UnsupportedCapability)` when
/// `metadata.referenceSystem` declares an unsupported CRS.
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
            .map(json_value_display)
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
    let crs = parse_reference_system(metadata.and_then(|m| m.get("referenceSystem")))?;

    let transform = read_transform(obj.get("transform"))?;
    let mut vertices = resolve_vertices(raw_vertices, &transform)?;
    if crs != CrsSpec::GeographicWgs84 {
        for (i, v) in vertices.iter_mut().enumerate() {
            let (lon, lat) = utm_to_lon_lat(v[0], v[1], crs)
                .map_err(|err| Failure::malformed(format!("vertices[{i}]: {}", err.detail())))?;
            v[0] = lon;
            v[1] = lat;
        }
    }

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

    let mut parent_by_child: BTreeMap<&str, &str> = BTreeMap::new();
    for (cand_id, cand) in &all {
        if cand.obj_type == "Building" {
            for child in &cand.children {
                parent_by_child
                    .entry(child.as_str())
                    .or_insert(cand_id.as_str());
            }
        }
    }

    let doc_ctx = DocParseContext {
        all: &all,
        parent_by_child: &parent_by_child,
        vertices: &vertices,
        crs,
        dataset,
        doc_version,
        options,
    };
    for (id, co) in &all {
        if co.obj_type != "Building" && co.obj_type != "BuildingPart" {
            continue;
        }
        process_object(id, co, &doc_ctx, &mut out);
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
        assert_eq!(roof.faces_3d.len(), 2);
        let max_face_z = roof
            .faces_3d
            .iter()
            .flat_map(|rings| rings.iter().flatten())
            .map(|p| p[2])
            .fold(f64::NEG_INFINITY, f64::max);
        assert_eq!(max_face_z, 5.0);
        for rings in &roof.faces_3d {
            assert_eq!(rings.len(), 1);
            assert_eq!(rings[0].first(), rings[0].last());
            assert!(rings[0].len() >= 4);
        }

        // Flat RoofSurface at eaves elevation -> RoofShape::Flat, no ridge_height, no UnknownRoof issue, empty faces_3d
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
        assert!(flat_roof.faces_3d.is_empty());

        // Real-world OGC CityGML/CityJSON LoD2 (3DBAG / AdV Bavaria) includes `attributes.measuredHeight`
        // equal to ground-to-ridge height (5.0 m): LoD >= 2 geometry must still win as AuthoritativeLod
        // eaves height (3.0 m) and preserve 3D pitched roof faces + ridge height (5.0 m).
        let mut pitched_with_measured = pitched_roof_doc();
        pitched_with_measured["CityObjects"]["pitched-1"]["attributes"]["measuredHeight"] =
            json!(5.0);
        let r_meas =
            parse_cityjson(&pitched_with_measured, &CityJsonParseOptions::default()).unwrap();
        let c_meas = &r_meas.candidates[0];
        let h_meas = c_meas.height.as_ref().unwrap();
        assert_eq!(h_meas.method, HeightMethod::AuthoritativeLod);
        assert_eq!(h_meas.quality.level, DataQualityLevel::Authoritative);
        assert_eq!(h_meas.value, 3.0);
        let roof_meas = c_meas.roof.as_ref().unwrap();
        assert_eq!(roof_meas.ridge_height, Some(5.0));
        assert_eq!(roof_meas.faces_3d.len(), 2);

        // LoD < 2 ("1.3") does NOT populate surveyed `faces_3d`.
        let mut pitched_lod1 = pitched_roof_doc();
        pitched_lod1["CityObjects"]["pitched-1"]["geometry"][0]["lod"] = json!("1.3");
        let r_lod1 = parse_cityjson(&pitched_lod1, &CityJsonParseOptions::default()).unwrap();
        assert!(
            r_lod1.candidates[0]
                .roof
                .as_ref()
                .unwrap()
                .faces_3d
                .is_empty()
        );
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
        assert!(
            r_orphan.failures[0]
                .detail()
                .contains("no resolvable parent")
        );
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
            doc.as_object_mut()
                .unwrap()
                .insert("metadata".to_string(), json!({ "referenceSystem": crs }));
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
        bad_ref_type
            .as_object_mut()
            .unwrap()
            .insert("metadata".to_string(), json!({ "referenceSystem": 4326 }));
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

    #[test]
    fn epsg_25832_munich_lod2_reprojection_provenance_and_utm_bounds() {
        use crate::crs::lon_lat_to_utm;

        let munich_crs = CrsSpec::Etrs89Utm {
            epsg: 25832,
            zone: 32,
        };
        let (e0, n0) = lon_lat_to_utm(11.5756, 48.1372, munich_crs).unwrap();

        // 10 m x 12 m Munich LoD2 gabled building at 515 m AMSL, eaves 10 m (525 m), ridge 15 m (530 m),
        // including a vertical gable-end RoofSurface triangle sharing (e, n) across eaves/ridge z.
        let munich_doc = json!({
            "type": "CityJSON",
            "version": "1.1",
            "metadata": {
                "referenceSystem": "https://www.opengis.net/def/crs/EPSG/0/25832"
            },
            "transform": {
                "scale": [0.001, 0.001, 0.001],
                "translate": [e0, n0, 515.0]
            },
            "vertices": [
                [0, 0, 0],
                [10000, 0, 0],
                [10000, 12000, 0],
                [0, 12000, 0],
                [0, 0, 10000],
                [10000, 0, 10000],
                [10000, 12000, 10000],
                [0, 12000, 10000],
                [10000, 6000, 15000],
                [0, 6000, 15000],
                [0, 6000, 10000]
            ],
            "CityObjects": {
                "DEBY_LOD2_Marienplatz": {
                    "type": "Building",
                    "attributes": { "roofType": "gabled" },
                    "geometry": [{
                        "type": "Solid",
                        "lod": "2.2",
                        "boundaries": [[
                            [[0, 1, 2, 3]],
                            [[0, 1, 5, 4]],
                            [[1, 2, 6, 5]],
                            [[2, 3, 7, 6]],
                            [[3, 0, 4, 7]],
                            [[4, 5, 8, 9]],
                            [[6, 7, 9, 8]],
                            [[4, 10, 9]]
                        ]],
                        "semantics": {
                            "surfaces": [
                                { "type": "GroundSurface" },
                                { "type": "WallSurface" },
                                { "type": "RoofSurface" }
                            ],
                            "values": [[0, 1, 1, 1, 1, 2, 2, 2]]
                        }
                    }]
                }
            }
        });

        let parsed = parse_cityjson(&munich_doc, &CityJsonParseOptions::default()).unwrap();
        assert!(parsed.failures.is_empty());
        assert_eq!(parsed.candidates.len(), 1);
        let cand = &parsed.candidates[0];

        let Footprint::Polygon(rings) = &cand.footprint else {
            panic!("expected Polygon footprint");
        };
        assert!((rings[0][0][0] - 11.5756).abs() < 1e-8);
        assert!((rings[0][0][1] - 48.1372).abs() < 1e-8);
        assert_eq!(rings[0].first(), rings[0].last());

        let expected_assumption = "reprojected from EPSG:25832 (ETRS89 / UTM zone 32N) to WGS84 via 6th-order Krüger Transverse Mercator; ETRS89 treated as coincident with WGS84 ensemble (< 1 m tectonic offset)";
        assert!(
            cand.footprint_quality
                .assumptions
                .iter()
                .any(|a| a == expected_assumption),
            "assumptions {:?} missing exact EPSG:25832 provenance",
            cand.footprint_quality.assumptions
        );

        assert_eq!(cand.height.as_ref().unwrap().value, 10.0);
        let roof = cand.roof.as_ref().unwrap();
        assert_eq!(roof.shape, RoofShape::Gabled);
        assert_eq!(roof.ridge_height, Some(15.0));
        assert_eq!(roof.faces_3d.len(), 3);
        let max_z = roof
            .faces_3d
            .iter()
            .flat_map(|r| r.iter().flatten())
            .map(|p| p[2])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((max_z - 15.0).abs() < 1e-9);

        // Southern Hemisphere WGS84 UTM (EPSG:32756 Sydney) records 56S provenance string
        let sydney_crs = CrsSpec::Wgs84Utm {
            epsg: 32756,
            zone: 56,
            north: false,
        };
        let (se, sn) = lon_lat_to_utm(151.2093, -33.8688, sydney_crs).unwrap();
        let sydney_doc = json!({
            "type": "CityJSON",
            "version": "1.1",
            "metadata": { "referenceSystem": "EPSG:32756" },
            "transform": { "scale": [1.0, 1.0, 1.0], "translate": [se, sn, 0.0] },
            "vertices": [[0, 0, 0], [10, 0, 0], [10, 10, 0], [0, 10, 0], [0, 0, 8], [10, 0, 8], [10, 10, 8], [0, 10, 8]],
            "CityObjects": {
                "syd-1": {
                    "type": "Building",
                    "geometry": [{ "type": "Solid", "lod": "1.2", "boundaries": [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]] }]
                }
            }
        });
        let r_syd = parse_cityjson(&sydney_doc, &CityJsonParseOptions::default()).unwrap();
        assert!(
            r_syd.candidates[0]
                .footprint_quality
                .assumptions
                .iter()
                .any(|a| a == "reprojected from EPSG:32756 (WGS 84 / UTM zone 56S) to geographic WGS84 via 6th-order Krüger Transverse Mercator")
        );

        // Out-of-range UTM vertex [0, 0, 0] rejected as malformed-input
        let bad_utm_doc = json!({
            "type": "CityJSON",
            "version": "1.1",
            "metadata": { "referenceSystem": "EPSG:25832" },
            "vertices": [[0, 0, 0], [10, 0, 0], [10, 10, 0], [0, 10, 0]],
            "CityObjects": {
                "b-1": {
                    "type": "Building",
                    "attributes": { "measuredHeight": 5 },
                    "geometry": [{ "type": "MultiSurface", "lod": "1", "boundaries": [[[0, 1, 2, 3]]] }]
                }
            }
        });
        let bad_utm_err =
            parse_cityjson(&bad_utm_doc, &CityJsonParseOptions::default()).unwrap_err();
        assert_eq!(bad_utm_err.kind_str(), "malformed-input");

        // EPSG:7415 and EPSG:27700 rejected as unsupported-capability
        for (crs_uri, expected_code) in [
            ("EPSG:7415", "EPSG:7415"),
            ("https://www.opengis.net/def/crs/EPSG/0/7415", "EPSG:7415"),
            ("EPSG:27700", "EPSG:27700"),
            ("https://www.opengis.net/def/crs/EPSG/0/27700", "EPSG:27700"),
        ] {
            let mut doc = box_doc();
            doc.as_object_mut().unwrap().insert(
                "metadata".to_string(),
                json!({ "referenceSystem": crs_uri }),
            );
            let err = parse_cityjson(&doc, &CityJsonParseOptions::default()).unwrap_err();
            assert_eq!(err.kind_str(), "unsupported-capability");
            assert!(err.detail().contains(expected_code));
        }
    }
}
