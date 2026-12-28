//! Overpass JSON -> world model obstacles or `BuildingCandidate`s.
//! Deterministic, pure, independent per-feature failure isolation.

use crate::geometry::{
    OsmElement, OsmIndex, OsmNode, OsmRelation, OsmRelationMember, OsmWay, assemble_polygons,
    close_ring, index_elements, stitch_rings, way_positions,
};
use crate::height::{
    OsmParseOptions, PROVIDER, TagLength, Tags, build_building_candidate, fallback_top,
    legacy_height_quality, resolve_building_height, tag_length, validate_top,
};
use crate::vegetation::{
    DEFAULT_CROWN_RADIUS_M, GeometryProvenance, build_vegetation, crown_ring, veg_kind,
};
use opensun_data_model::{
    BuildingCandidate, BuildingObstacle, Failure, Footprint, Geometry, OpenSunResult,
    VegetationKind, VegetationObstacle, parse_building_obstacle, parse_footprint_value,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OsmParseResult {
    pub buildings: Vec<BuildingObstacle>,
    pub vegetation: Vec<VegetationObstacle>,
    /// One entry per feature that could not be converted. Never aborts the batch.
    pub failures: Vec<Failure>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OsmCandidateResult {
    pub candidates: Vec<BuildingCandidate>,
    pub vegetation: Vec<VegetationObstacle>,
    pub failures: Vec<Failure>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Obstacles,
    Candidates,
}

struct Sink {
    mode: Mode,
    buildings: Vec<BuildingObstacle>,
    candidates: Vec<BuildingCandidate>,
    vegetation: Vec<VegetationObstacle>,
    failures: Vec<Failure>,
}

impl Sink {
    fn new(mode: Mode) -> Self {
        Self {
            mode,
            buildings: Vec::new(),
            candidates: Vec::new(),
            vegetation: Vec::new(),
            failures: Vec::new(),
        }
    }
}

fn is_building(tags: &Tags) -> bool {
    tags.get("building").is_some_and(|v| v != "no")
        || tags.get("building:part").is_some_and(|v| v != "no")
}

fn push_parsed<T>(
    result: OpenSunResult<T>,
    into: &mut Vec<T>,
    failures: &mut Vec<Failure>,
    source: &str,
) {
    match result {
        Ok(val) => into.push(val),
        Err(Failure::MalformedInput { detail, .. }) => {
            failures.push(Failure::malformed_with_source(detail, source));
        }
        Err(other) => failures.push(other),
    }
}

fn building_from(
    id: &str,
    tags: &Tags,
    footprint: Footprint,
    options: &OsmParseOptions,
    sink: &mut Sink,
) {
    let resolved = match resolve_building_height(tags, options) {
        Ok(r) => r,
        Err(reason) => {
            sink.failures
                .push(Failure::malformed_with_source(reason, id));
            return;
        }
    };

    if sink.mode == Mode::Candidates {
        let raw_fp = json!(footprint);
        if let Err(err) = parse_footprint_value(&raw_fp, &format!("building[{id}].footprint")) {
            sink.failures
                .push(Failure::malformed_with_source(err.detail(), id));
            return;
        }
        sink.candidates
            .push(build_building_candidate(id, tags, footprint, &resolved));
        return;
    }

    let top = resolved.top.unwrap_or_else(|| fallback_top(tags, options));
    if let Some(invalid) = validate_top(&top, resolved.base_height) {
        sink.failures
            .push(Failure::malformed_with_source(invalid, id));
        return;
    }

    let raw = json!({
        "id": id,
        "footprint": footprint,
        "baseHeight": resolved.base_height,
        "roofHeight": top.metres,
        "heightQuality": legacy_height_quality(top.method).as_str(),
        "source": { "provider": PROVIDER, "sourceId": id },
    });
    push_parsed(
        parse_building_obstacle(&raw),
        &mut sink.buildings,
        &mut sink.failures,
        id,
    );
}

fn vegetation_from(
    id: &str,
    tags: &Tags,
    kind: VegetationKind,
    geometry: &Geometry,
    lat: f64,
    geometry_provenance: GeometryProvenance,
    sink: &mut Sink,
) {
    push_parsed(
        build_vegetation(id, tags, kind, geometry, lat, geometry_provenance),
        &mut sink.vegetation,
        &mut sink.failures,
        id,
    );
}

fn parse_node(node: &OsmNode, sink: &mut Sink) {
    if veg_kind(&node.tags) != Some(VegetationKind::Tree) {
        return;
    }
    let id = format!("node/{}", node.id);
    let crown = tag_length(&node.tags, "diameter_crown");
    let (radius, from_tag) = match crown {
        TagLength::Bad(raw) => {
            sink.failures.push(Failure::malformed_with_source(
                format!("diameter_crown=\"{raw}\" is not a length"),
                &id,
            ));
            return;
        }
        TagLength::Ok(metres) => (metres / 2.0, true),
        TagLength::Absent => (DEFAULT_CROWN_RADIUS_M, false),
    };
    if radius <= 0.0 {
        let raw = node
            .tags
            .get("diameter_crown")
            .map(String::as_str)
            .unwrap_or("");
        sink.failures.push(Failure::malformed_with_source(
            format!("diameter_crown=\"{raw}\" is not positive"),
            &id,
        ));
        return;
    }

    let geometry = Geometry::Polygon(vec![crown_ring(node.lon, node.lat, radius)]);
    vegetation_from(
        &id,
        &node.tags,
        VegetationKind::Tree,
        &geometry,
        node.lat,
        GeometryProvenance::Derived {
            radius_m: radius,
            from_tag,
        },
        sink,
    );
}

fn parse_way(way: &OsmWay, index: &OsmIndex, options: &OsmParseOptions, sink: &mut Sink) {
    let veg = veg_kind(&way.tags);
    if !is_building(&way.tags) && veg.is_none() {
        return;
    }
    let id = format!("way/{}", way.id);

    let line = match way_positions(way, index) {
        Ok(pos) => pos,
        Err(reason) => {
            sink.failures
                .push(Failure::malformed_with_source(reason, &id));
            return;
        }
    };
    let lat = line.first().and_then(|p| p.get(1)).copied().unwrap_or(0.0);

    if is_building(&way.tags) {
        let ring = match close_ring(&line, &id) {
            Ok(r) => r,
            Err(reason) => {
                sink.failures
                    .push(Failure::malformed_with_source(reason, &id));
                return;
            }
        };
        building_from(
            &id,
            &way.tags,
            Footprint::Polygon(vec![ring]),
            options,
            sink,
        );
        return;
    }

    let Some(veg) = veg else {
        return;
    };

    if matches!(veg, VegetationKind::TreeRow | VegetationKind::Hedge) {
        let geom = Geometry::LineString(line);
        vegetation_from(
            &id,
            &way.tags,
            veg,
            &geom,
            lat,
            GeometryProvenance::Explicit,
            sink,
        );
        return;
    }

    let ring = match close_ring(&line, &id) {
        Ok(r) => r,
        Err(reason) => {
            sink.failures
                .push(Failure::malformed_with_source(reason, &id));
            return;
        }
    };
    let geom = Geometry::Polygon(vec![ring]);
    vegetation_from(
        &id,
        &way.tags,
        veg,
        &geom,
        lat,
        GeometryProvenance::Explicit,
        sink,
    );
}

fn parse_relation(
    relation: &OsmRelation,
    index: &OsmIndex,
    options: &OsmParseOptions,
    sink: &mut Sink,
) {
    let veg = veg_kind(&relation.tags);
    if !is_building(&relation.tags) && veg.is_none() {
        return;
    }
    let id = format!("relation/{}", relation.id);
    if relation.tags.get("type").map(String::as_str) != Some("multipolygon") {
        let rtype = relation
            .tags
            .get("type")
            .map(String::as_str)
            .unwrap_or("(none)");
        sink.failures.push(Failure::malformed_with_source(
            format!("relation type \"{rtype}\" is not supported"),
            &id,
        ));
        return;
    }

    let mut outer_lines = Vec::new();
    let mut inner_lines = Vec::new();
    let mut seen: BTreeMap<String, &'static str> = BTreeMap::new();

    for member in &relation.members {
        let key = format!("{}/{}", member.member_type, member.ref_id);
        let role = if member.role == "inner" {
            "inner"
        } else {
            "outer"
        };
        if let Some(&prev) = seen.get(&key) {
            if prev == role {
                continue;
            }
            sink.failures.push(Failure::malformed_with_source(
                format!("member {key} is listed as both outer and inner"),
                &id,
            ));
            return;
        }
        seen.insert(key.clone(), role);

        if member.member_type != "way" {
            sink.failures.push(Failure::malformed_with_source(
                format!("member {key} is not a way; nested relations unsupported"),
                &id,
            ));
            return;
        }
        let Some(way) = index.ways.get(&member.ref_id) else {
            sink.failures.push(Failure::malformed_with_source(
                format!("missing member way {}", member.ref_id),
                &id,
            ));
            return;
        };
        let positions = match way_positions(way, index) {
            Ok(p) => p,
            Err(reason) => {
                sink.failures
                    .push(Failure::malformed_with_source(reason, &id));
                return;
            }
        };
        if member.role == "inner" {
            inner_lines.push(positions);
        } else {
            outer_lines.push(positions);
        }
    }

    if outer_lines.is_empty() {
        sink.failures.push(Failure::malformed_with_source(
            "multipolygon has no outer member",
            &id,
        ));
        return;
    }

    let outers = match stitch_rings(&outer_lines, &id) {
        Ok(o) => o,
        Err(reason) => {
            sink.failures
                .push(Failure::malformed_with_source(reason, &id));
            return;
        }
    };
    let inners = if inner_lines.is_empty() {
        Vec::new()
    } else {
        match stitch_rings(&inner_lines, &id) {
            Ok(i) => i,
            Err(reason) => {
                sink.failures
                    .push(Failure::malformed_with_source(reason, &id));
                return;
            }
        }
    };

    let lat = outers
        .first()
        .and_then(|r| r.first())
        .and_then(|p| p.get(1))
        .copied()
        .unwrap_or(0.0);
    let mut polygons = assemble_polygons(outers, inners);
    let footprint = if polygons.len() == 1 {
        Footprint::Polygon(polygons.remove(0))
    } else {
        Footprint::MultiPolygon(polygons)
    };

    if is_building(&relation.tags) {
        building_from(&id, &relation.tags, footprint, options, sink);
    } else if veg == Some(VegetationKind::Wood) {
        let geom = footprint.to_geometry();
        vegetation_from(
            &id,
            &relation.tags,
            VegetationKind::Wood,
            &geom,
            lat,
            GeometryProvenance::Explicit,
            sink,
        );
    } else {
        let veg_name = veg.map(|v| v.as_str()).unwrap_or("");
        sink.failures.push(Failure::malformed_with_source(
            format!("vegetation \"{veg_name}\" is not an area feature"),
            &id,
        ));
    }
}

fn extract_tags(raw: Option<&Value>) -> Tags {
    let mut tags = Tags::new();
    if let Some(obj) = raw.and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                tags.insert(k.clone(), s.to_string());
            }
        }
    }
    tags
}

fn parse_element(v: &Value) -> Option<OsmElement> {
    let obj = v.as_object()?;
    let id = obj.get("id")?.as_i64()?;
    let tags = extract_tags(obj.get("tags"));
    match obj.get("type")?.as_str()? {
        "node" => {
            let lat = obj.get("lat")?.as_f64().filter(|n| n.is_finite())?;
            let lon = obj.get("lon")?.as_f64().filter(|n| n.is_finite())?;
            Some(OsmElement::Node(OsmNode { id, lat, lon, tags }))
        }
        "way" => {
            let raw_nodes = obj.get("nodes")?.as_array()?;
            let mut nodes = Vec::with_capacity(raw_nodes.len());
            for n in raw_nodes {
                nodes.push(n.as_i64()?);
            }
            Some(OsmElement::Way(OsmWay { id, nodes, tags }))
        }
        "relation" => {
            let raw_members = obj.get("members")?.as_array()?;
            let mut members = Vec::with_capacity(raw_members.len());
            for m in raw_members {
                let m_obj = m.as_object()?;
                let member_type = m_obj.get("type")?.as_str()?.to_string();
                let ref_id = m_obj.get("ref")?.as_i64()?;
                let role = m_obj
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                members.push(OsmRelationMember {
                    member_type,
                    ref_id,
                    role,
                });
            }
            Some(OsmElement::Relation(OsmRelation { id, members, tags }))
        }
        _ => None,
    }
}

fn parse_elements(raw: &Value, options: &OsmParseOptions, sink: &mut Sink) -> OpenSunResult<()> {
    let Some(raw_elements) = raw
        .as_object()
        .and_then(|o| o.get("elements"))
        .and_then(Value::as_array)
    else {
        return Err(Failure::malformed(
            "Overpass response has no `elements` array",
        ));
    };

    let mut elements = Vec::with_capacity(raw_elements.len());
    for (i, item) in raw_elements.iter().enumerate() {
        match parse_element(item) {
            Some(el) => elements.push(el),
            None => sink.failures.push(Failure::malformed_with_source(
                "element is not a usable node/way/relation",
                format!("elements[{i}]"),
            )),
        }
    }

    let index = index_elements(&elements);
    let mut consumed = BTreeSet::new();
    for rel in index.relations.values() {
        if rel.tags.get("type").map(String::as_str) == Some("multipolygon") {
            for member in &rel.members {
                if member.member_type == "way" {
                    consumed.insert(member.ref_id);
                }
            }
        }
    }

    for element in &elements {
        match element {
            OsmElement::Node(node) => parse_node(node, sink),
            OsmElement::Way(way) => {
                if !consumed.contains(&way.id) {
                    parse_way(way, &index, options, sink);
                }
            }
            OsmElement::Relation(rel) => parse_relation(rel, &index, options, sink),
        }
    }

    Ok(())
}

/// Overpass JSON -> legacy obstacles + per-feature failures (applies fallback building height).
pub fn parse_overpass_json(
    raw: &Value,
    options: &OsmParseOptions,
) -> OpenSunResult<OsmParseResult> {
    let mut sink = Sink::new(Mode::Obstacles);
    parse_elements(raw, options, &mut sink)?;
    Ok(OsmParseResult {
        buildings: sink.buildings,
        vegetation: sink.vegetation,
        failures: sink.failures,
    })
}

/// Overpass JSON -> normalized building candidates + vegetation obstacles + per-feature failures.
/// Leaves `height` absent when OSM states nothing.
pub fn parse_overpass_candidates(
    raw: &Value,
    options: &OsmParseOptions,
) -> OpenSunResult<OsmCandidateResult> {
    let mut sink = Sink::new(Mode::Candidates);
    parse_elements(raw, options, &mut sink)?;
    Ok(OsmCandidateResult {
        candidates: sink.candidates,
        vegetation: sink.vegetation,
        failures: sink.failures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::length::parse_length_metres;
    use opensun_data_model::{
        DataQualityIssue, DataQualityLevel, HeightMethod, HeightQuality, LeafType, PhenologyWindow,
        RoofShape, Source,
    };

    fn node(id: i64, lon: f64, lat: f64, tags: Option<Value>) -> Value {
        let mut obj = json!({ "type": "node", "id": id, "lon": lon, "lat": lat });
        if let Some(t) = tags {
            obj.as_object_mut().unwrap().insert("tags".to_string(), t);
        }
        obj
    }

    fn way(id: i64, nodes: &[i64], tags: Option<Value>) -> Value {
        let mut obj = json!({ "type": "way", "id": id, "nodes": nodes });
        if let Some(t) = tags {
            obj.as_object_mut().unwrap().insert("tags".to_string(), t);
        }
        obj
    }

    fn relation(id: i64, members: Value, tags: Value) -> Value {
        json!({ "type": "relation", "id": id, "members": members, "tags": tags })
    }

    fn square_nodes() -> Vec<Value> {
        vec![
            node(1, 0.0, 0.0, None),
            node(2, 0.001, 0.0, None),
            node(3, 0.001, 0.001, None),
            node(4, 0.0, 0.001, None),
        ]
    }

    fn square_way(tags: Value) -> Value {
        way(10, &[1, 2, 3, 4, 1], Some(tags))
    }

    fn parse_building(tags: Value, options: OsmParseOptions) -> OsmParseResult {
        let mut elements = square_nodes();
        elements.push(square_way(tags));
        parse_overpass_json(&json!({ "elements": elements }), &options).unwrap()
    }

    fn parse_candidates(tags: Value, options: OsmParseOptions) -> OsmCandidateResult {
        let mut elements = square_nodes();
        elements.push(square_way(tags));
        parse_overpass_candidates(&json!({ "elements": elements }), &options).unwrap()
    }

    fn assert_close(actual: f64, expected: f64, tol: f64) {
        assert!(
            (actual - expected).abs() <= tol,
            "expected {expected} ± {tol}, got {actual}"
        );
    }

    #[test]
    fn parse_length_metres_reads_bare_and_explicit_metre_units() {
        assert_eq!(parse_length_metres("12"), Some(12.0));
        assert_eq!(parse_length_metres("12.5"), Some(12.5));
        assert_eq!(parse_length_metres("12 m"), Some(12.0));
        assert_eq!(parse_length_metres("12m"), Some(12.0));
        assert_eq!(parse_length_metres("12 metre"), Some(12.0));
        assert_eq!(parse_length_metres("12 metres"), Some(12.0));
        assert_eq!(parse_length_metres("12 meter"), Some(12.0));
        assert_eq!(parse_length_metres("12 meters"), Some(12.0));
        assert_eq!(parse_length_metres("  12.5 METRES "), Some(12.5));
    }

    #[test]
    fn parse_length_metres_reads_feet_and_inches() {
        assert_close(parse_length_metres("12'").unwrap(), 3.6576, 1e-6);
        assert_close(parse_length_metres("12 ft").unwrap(), 3.6576, 1e-6);
        assert_close(parse_length_metres("12 feet").unwrap(), 3.6576, 1e-6);
        assert_close(parse_length_metres("12'6\"").unwrap(), 3.8100, 1e-6);
        assert_close(parse_length_metres("12' 6''").unwrap(), 3.8100, 1e-6);
        assert_close(parse_length_metres("12 ft 6 in").unwrap(), 3.8100, 1e-6);
        assert_close(
            parse_length_metres("12 feet 6 inches").unwrap(),
            3.8100,
            1e-6,
        );
    }

    #[test]
    fn parse_length_metres_rejects_nonsense_and_commas() {
        for s in [
            "",
            "   ",
            "high",
            "about 12",
            "12-15",
            "12 storeys",
            "~12",
            "12 m or so",
            "1,234",
            "12,5",
            "0x10",
            "1e3",
            "-5",
            "12.",
            ".5",
            "12''",
        ] {
            assert_eq!(parse_length_metres(s), None, "should reject {s:?}");
        }
    }

    #[test]
    fn building_height_resolution_hierarchy() {
        // height -> explicit
        let b = &parse_building(
            json!({ "building": "house", "height": "12" }),
            OsmParseOptions::default(),
        )
        .buildings[0];
        assert_eq!(b.roof_height, 12.0);
        assert_eq!(b.height_quality, HeightQuality::Explicit);

        // building:height -> explicit, feet converted
        let b = &parse_building(
            json!({ "building": "yes", "building:height": "40'" }),
            OsmParseOptions::default(),
        )
        .buildings[0];
        assert_close(b.roof_height, 12.192, 1e-6);
        assert_eq!(b.height_quality, HeightQuality::Explicit);

        // building:levels -> levels, default & custom floor height
        let b = &parse_building(
            json!({ "building": "yes", "building:levels": "3" }),
            OsmParseOptions::default(),
        )
        .buildings[0];
        assert_eq!(b.roof_height, 9.0);
        assert_eq!(b.height_quality, HeightQuality::Levels);

        let custom = &parse_building(
            json!({ "building": "yes", "building:levels": "3" }),
            OsmParseOptions {
                floor_height_metres: 4.0,
                ..OsmParseOptions::default()
            },
        )
        .buildings[0];
        assert_eq!(custom.roof_height, 12.0);

        // prefers building:levels over building-type table
        let b = &parse_building(
            json!({ "building": "house", "building:levels": "4" }),
            OsmParseOptions::default(),
        )
        .buildings[0];
        assert_eq!(b.roof_height, 12.0);
        assert_eq!(b.height_quality, HeightQuality::Levels);
    }

    #[test]
    fn building_levels_rejects_non_plain_decimal_and_handles_basement_min_level() {
        for raw in ["0x10", "1e3", "3+", "many", "3 levels", "-2"] {
            let r = parse_building(
                json!({ "building": "yes", "building:levels": raw }),
                OsmParseOptions::default(),
            );
            assert!(r.buildings.is_empty());
            assert!(r.failures[0].detail().contains(raw));
        }

        let basement = &parse_building(
            json!({ "building": "yes", "height": "9", "building:min_level": "-1" }),
            OsmParseOptions::default(),
        )
        .buildings[0];
        assert_eq!(basement.base_height, -3.0);

        let hex_min = parse_building(
            json!({ "building": "yes", "building:min_level": "0x2" }),
            OsmParseOptions::default(),
        );
        assert_eq!(hex_min.failures.len(), 1);
    }

    #[test]
    fn all_27_building_types_and_fallback_and_survey_tag() {
        let table = [
            ("house", 6.0),
            ("detached", 6.0),
            ("semidetached_house", 6.0),
            ("terrace", 8.0),
            ("bungalow", 4.0),
            ("garage", 2.5),
            ("garages", 2.5),
            ("shed", 2.5),
            ("hut", 2.5),
            ("carport", 2.5),
            ("roof", 3.0),
            ("apartments", 12.0),
            ("residential", 9.0),
            ("office", 15.0),
            ("commercial", 9.0),
            ("retail", 6.0),
            ("supermarket", 6.0),
            ("industrial", 8.0),
            ("warehouse", 9.0),
            ("school", 9.0),
            ("university", 12.0),
            ("hospital", 20.0),
            ("church", 15.0),
            ("cathedral", 25.0),
            ("chapel", 8.0),
            ("barn", 7.0),
            ("greenhouse", 4.0),
        ];
        assert_eq!(table.len(), 27);
        for (btype, expected_h) in table {
            let b = &parse_building(json!({ "building": btype }), OsmParseOptions::default())
                .buildings[0];
            assert_eq!(b.roof_height, expected_h, "building={btype}");
            assert_eq!(b.height_quality, HeightQuality::Inferred);
        }

        // unknown type -> default constant
        let unknown =
            &parse_building(json!({ "building": "yes" }), OsmParseOptions::default()).buildings[0];
        assert_eq!(unknown.roof_height, 8.0);
        assert_eq!(unknown.height_quality, HeightQuality::Default);

        // never claims surveyed even with source=survey
        let survey = &parse_building(
            json!({ "building": "yes", "height": "12", "source": "survey" }),
            OsmParseOptions::default(),
        )
        .buildings[0];
        assert_eq!(survey.height_quality, HeightQuality::Explicit);
    }

    #[test]
    fn min_height_and_nonsense_height_and_roof_below_base() {
        let b = &parse_building(
            json!({ "building": "yes", "height": "20", "min_height": "6" }),
            OsmParseOptions::default(),
        )
        .buildings[0];
        assert_eq!(b.base_height, 6.0);

        let levels = &parse_building(
            json!({ "building": "yes", "building:levels": "5", "building:min_level": "2" }),
            OsmParseOptions::default(),
        )
        .buildings[0];
        assert_eq!(levels.base_height, 6.0);
        assert_eq!(levels.roof_height, 15.0);

        let bad = parse_building(
            json!({ "building": "house", "height": "about 12" }),
            OsmParseOptions::default(),
        );
        assert!(bad.buildings.is_empty());
        assert_eq!(
            bad.failures[0],
            Failure::MalformedInput {
                detail: "height=\"about 12\" is not a length".to_string(),
                source: Some("way/10".to_string()),
            }
        );

        let inverted = parse_building(
            json!({ "building": "yes", "height": "5", "min_height": "9" }),
            OsmParseOptions::default(),
        );
        assert!(inverted.buildings.is_empty());
        assert_eq!(inverted.failures.len(), 1);
    }

    #[test]
    fn geometry_assembly_and_multipolygon_edge_cases() {
        // closes an unclosed building way
        let mut els = square_nodes();
        els.push(way(10, &[1, 2, 3, 4], Some(json!({ "building": "yes" }))));
        let r =
            parse_overpass_json(&json!({ "elements": els }), &OsmParseOptions::default()).unwrap();
        let Footprint::Polygon(rings) = &r.buildings[0].footprint else {
            panic!("expected Polygon");
        };
        assert_eq!(rings[0].len(), 5);

        // multipolygon with hole from unclosed split members
        let mp_elements = json!({
            "elements": [
                node(1, 0.0, 0.0, None),
                node(2, 0.01, 0.0, None),
                node(3, 0.01, 0.01, None),
                node(4, 0.0, 0.01, None),
                node(5, 0.002, 0.002, None),
                node(6, 0.004, 0.002, None),
                node(7, 0.004, 0.004, None),
                node(8, 0.002, 0.004, None),
                way(11, &[1, 2, 3], None),
                way(12, &[3, 4, 1], None),
                way(13, &[5, 6, 7, 8, 5], None),
                relation(
                    20,
                    json!([
                        { "type": "way", "ref": 11, "role": "outer" },
                        { "type": "way", "ref": 12, "role": "outer" },
                        { "type": "way", "ref": 13, "role": "inner" }
                    ]),
                    json!({ "type": "multipolygon", "building": "yes", "height": "15" })
                )
            ]
        });
        let r = parse_overpass_json(&mp_elements, &OsmParseOptions::default()).unwrap();
        assert!(r.failures.is_empty());
        assert_eq!(r.buildings.len(), 1);
        let Footprint::Polygon(rings) = &r.buildings[0].footprint else {
            panic!("expected Polygon");
        };
        assert_eq!(rings.len(), 2);
        assert_eq!(rings[0].len(), 5);
        assert_eq!(r.buildings[0].roof_height, 15.0);

        // reverses a member way that runs against the ring direction
        let rev_elements = json!({
            "elements": [
                node(1, 0.0, 0.0, None),
                node(2, 0.01, 0.0, None),
                node(3, 0.01, 0.01, None),
                node(4, 0.0, 0.01, None),
                way(11, &[1, 2, 3], None),
                way(12, &[1, 4, 3], None),
                relation(
                    20,
                    json!([
                        { "type": "way", "ref": 11, "role": "outer" },
                        { "type": "way", "ref": 12, "role": "outer" }
                    ]),
                    json!({ "type": "multipolygon", "building": "yes" })
                )
            ]
        });
        let r = parse_overpass_json(&rev_elements, &OsmParseOptions::default()).unwrap();
        assert!(r.failures.is_empty());
        let Footprint::Polygon(rings) = &r.buildings[0].footprint else {
            panic!("expected Polygon");
        };
        assert_eq!(
            rings[0],
            vec![
                vec![0.0, 0.0],
                vec![0.01, 0.0],
                vec![0.01, 0.01],
                vec![0.0, 0.01],
                vec![0.0, 0.0],
            ]
        );

        // duplicated member way under same role taken once
        let mut dup_els = square_nodes();
        dup_els.push(way(10, &[1, 2, 3, 4, 1], None));
        dup_els.push(relation(
            20,
            json!([
                { "type": "way", "ref": 10, "role": "outer" },
                { "type": "way", "ref": 10, "role": "outer" }
            ]),
            json!({ "type": "multipolygon", "building": "yes" }),
        ));
        let r = parse_overpass_json(&json!({ "elements": dup_els }), &OsmParseOptions::default())
            .unwrap();
        assert!(r.failures.is_empty());
        let Footprint::Polygon(rings) = &r.buildings[0].footprint else {
            panic!("expected Polygon");
        };
        assert_eq!(rings.len(), 1);

        // fails relation listing one way as both outer and inner
        let mut conflict_els = square_nodes();
        conflict_els.push(way(101, &[1, 2, 3, 4, 1], None));
        conflict_els.push(relation(
            20,
            json!([
                { "type": "way", "ref": 101, "role": "outer" },
                { "type": "way", "ref": 101, "role": "inner" }
            ]),
            json!({ "type": "multipolygon", "building": "yes" }),
        ));
        let r = parse_overpass_json(
            &json!({ "elements": conflict_els }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert!(r.buildings.is_empty());
        assert!(r.failures[0].detail().contains("both outer and inner"));

        // does not emit member ways twice when consumed by multipolygon
        let mut consumed_els = square_nodes();
        consumed_els.push(way(
            10,
            &[1, 2, 3, 4, 1],
            Some(json!({ "building": "yes" })),
        ));
        consumed_els.push(relation(
            20,
            json!([{ "type": "way", "ref": 10, "role": "outer" }]),
            json!({ "type": "multipolygon", "building": "yes" }),
        ));
        let r = parse_overpass_json(
            &json!({ "elements": consumed_els }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert_eq!(r.buildings.len(), 1);
        assert_eq!(r.buildings[0].id, "relation/20");

        // fails one feature, not batch, when node missing
        let mut partial_els = square_nodes();
        partial_els.push(way(
            10,
            &[1, 2, 3, 4, 1],
            Some(json!({ "building": "yes", "height": "9" })),
        ));
        partial_els.push(way(11, &[1, 2, 99, 1], Some(json!({ "building": "yes" }))));
        let r = parse_overpass_json(
            &json!({ "elements": partial_els }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert_eq!(r.buildings.len(), 1);
        assert_eq!(r.buildings[0].id, "way/10");
        assert!(r.failures[0].detail().contains("missing node 99"));

        // fails relation whose member node is missing
        let missing_rel_node = json!({
            "elements": [
                node(1, 0.0, 0.0, None),
                node(2, 0.01, 0.0, None),
                node(3, 0.01, 0.01, None),
                way(11, &[1, 2, 3, 77, 1], None),
                relation(
                    20,
                    json!([{ "type": "way", "ref": 11, "role": "outer" }]),
                    json!({ "type": "multipolygon", "building": "yes" })
                )
            ]
        });
        let r = parse_overpass_json(&missing_rel_node, &OsmParseOptions::default()).unwrap();
        assert!(r.buildings.is_empty());
        assert!(r.failures[0].detail().contains("missing node 77"));

        // fails nested relation
        let nested_rel = json!({
            "elements": [
                relation(
                    20,
                    json!([{ "type": "relation", "ref": 20, "role": "outer" }]),
                    json!({ "type": "multipolygon", "building": "yes" })
                )
            ]
        });
        let r = parse_overpass_json(&nested_rel, &OsmParseOptions::default()).unwrap();
        assert!(r.buildings.is_empty());
        assert!(
            r.failures[0]
                .detail()
                .contains("nested relations unsupported")
        );

        // fails multipolygon whose rings do not close
        let unclosed_rel = json!({
            "elements": [
                node(1, 0.0, 0.0, None),
                node(2, 0.01, 0.0, None),
                node(3, 0.01, 0.01, None),
                way(11, &[1, 2, 3], None),
                relation(
                    20,
                    json!([{ "type": "way", "ref": 11, "role": "outer" }]),
                    json!({ "type": "multipolygon", "building": "yes" })
                )
            ]
        });
        let r = parse_overpass_json(&unclosed_rel, &OsmParseOptions::default()).unwrap();
        assert!(r.failures[0].detail().contains("does not close"));

        // rejects non-Overpass responses
        assert!(parse_overpass_json(&json!({ "foo": 1 }), &OsmParseOptions::default()).is_err());
        assert!(parse_overpass_json(&Value::Null, &OsmParseOptions::default()).is_err());

        // reports unusable elements individually
        let bad_el = parse_overpass_json(
            &json!({ "elements": [{ "type": "way", "id": 1 }] }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert_eq!(
            bad_el.failures[0],
            Failure::MalformedInput {
                detail: "element is not a usable node/way/relation".to_string(),
                source: Some("elements[0]".to_string()),
            }
        );
    }

    #[test]
    fn vegetation_parsing_crown_lines_areas_and_phenology() {
        // mapped tree gets approximate 12-gon circular crown
        let r = parse_overpass_json(
            &json!({ "elements": [node(1, 10.0, 50.0, Some(json!({ "natural": "tree" })))] }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        let t = &r.vegetation[0];
        let Geometry::Polygon(rings) = &t.geometry else {
            panic!("expected Polygon");
        };
        assert_eq!(rings[0].len(), 13);
        assert_eq!(t.top_height, 10.0);
        assert_eq!(t.base_height, 0.0);
        assert_eq!(t.transmission.direct, 0.05);
        assert_eq!(
            t.source,
            Source {
                provider: "osm".to_string(),
                source_id: "node/1".to_string(),
            }
        );

        // diameter_crown used when tagged; nonsense rejected
        let wide = parse_overpass_json(
            &json!({
                "elements": [node(1, 0.0, 0.0, Some(json!({ "natural": "tree", "diameter_crown": "20 m", "height": "18" })))]
            }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        let narrow = parse_overpass_json(
            &json!({
                "elements": [node(1, 0.0, 0.0, Some(json!({ "natural": "tree" })))]
            }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        let spread = |v: &VegetationObstacle| match &v.geometry {
            Geometry::Polygon(r) => r[0][0][0].abs(),
            _ => 0.0,
        };
        assert!(spread(&wide.vegetation[0]) > spread(&narrow.vegetation[0]));

        let bad_crown = parse_overpass_json(
            &json!({
                "elements": [node(1, 0.0, 0.0, Some(json!({ "natural": "tree", "diameter_crown": "wide" })))]
            }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert!(bad_crown.vegetation.is_empty());
        assert!(bad_crown.failures[0].detail().contains("diameter_crown"));

        // tree_row and hedge modelled as centrelines
        let mut line_els = square_nodes();
        line_els.push(way(10, &[1, 2, 3], Some(json!({ "natural": "tree_row" }))));
        line_els.push(way(11, &[1, 4], Some(json!({ "barrier": "hedge" }))));
        let r = parse_overpass_json(
            &json!({ "elements": line_els }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert_eq!(r.vegetation[0].geometry.geometry_type_name(), "LineString");
        assert_eq!(r.vegetation[1].geometry.geometry_type_name(), "LineString");
        assert_eq!(r.vegetation[0].top_height, 10.0);
        assert_eq!(r.vegetation[1].top_height, 1.5);
        assert_eq!(r.vegetation[1].transmission.direct, 0.1);

        // wood/forest areas, needleleaved transmission, NH & SH phenology
        let mut wood_els = square_nodes();
        wood_els.push(square_way(json!({
            "natural": "wood",
            "leaf_type": "needleleaved",
            "height": "22"
        })));
        let r = parse_overpass_json(
            &json!({ "elements": wood_els }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert_eq!(r.vegetation[0].geometry.geometry_type_name(), "Polygon");
        assert_eq!(r.vegetation[0].top_height, 22.0);
        assert_eq!(r.vegetation[0].transmission.direct, 0.03);
        assert_eq!(r.vegetation[0].phenology, None);

        let mut nh_els = square_nodes();
        nh_els.push(square_way(json!({
            "landuse": "forest",
            "leaf_cycle": "deciduous"
        })));
        let nh = parse_overpass_json(&json!({ "elements": nh_els }), &OsmParseOptions::default())
            .unwrap();
        assert_eq!(
            nh.vegetation[0].phenology,
            Some(PhenologyWindow {
                leaf_on_start: 121,
                leaf_on_end: 305,
            })
        );

        let sh = parse_overpass_json(
            &json!({
                "elements": [node(1, 151.2, -33.86, Some(json!({ "natural": "tree", "leaf_cycle": "deciduous" })))]
            }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert_eq!(
            sh.vegetation[0].phenology,
            Some(PhenologyWindow {
                leaf_on_start: 305,
                leaf_on_end: 121,
            })
        );

        // rejects nonsense vegetation height
        let bad_h = parse_overpass_json(
            &json!({
                "elements": [node(1, 0.0, 0.0, Some(json!({ "natural": "tree", "height": "tall" })))]
            }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert!(bad_h.vegetation.is_empty());
        assert!(bad_h.failures[0].detail().contains("tall"));
    }

    #[test]
    fn candidates_building_height_methods_roof_and_prototype_keys() {
        // explicit height tag -> explicit-tag
        let c = &parse_candidates(
            json!({ "building": "house", "height": "12" }),
            OsmParseOptions::default(),
        )
        .candidates[0];
        let h = c.height.as_ref().unwrap();
        assert_eq!(h.value, 12.0);
        assert_eq!(h.method, HeightMethod::ExplicitTag);
        assert_eq!(h.quality.level, DataQualityLevel::Explicit);
        assert!(h.quality.issues.is_empty());

        // building:levels=4 -> 12 m, method levels, level derived
        let c = &parse_candidates(
            json!({ "building": "yes", "building:levels": "4" }),
            OsmParseOptions::default(),
        )
        .candidates[0];
        let h = c.height.as_ref().unwrap();
        assert_eq!(h.value, 12.0);
        assert_eq!(h.method, HeightMethod::Levels);
        assert_eq!(h.quality.level, DataQualityLevel::Derived);
        assert!(h.quality.assumptions[0].contains("3 m per storey"));
        assert!(h.quality.assumptions[0].contains("building:levels=4"));

        // no height info -> candidate height absent; legacy defaults to 8 m
        let cand = &parse_candidates(json!({ "building": "yes" }), OsmParseOptions::default())
            .candidates[0];
        assert!(cand.height.is_none());
        assert_eq!(cand.roof.as_ref().unwrap().shape, RoofShape::Unknown);
        assert_eq!(
            cand.roof.as_ref().unwrap().quality.issues,
            vec![DataQualityIssue::UnknownRoof]
        );

        // building type inference -> type-inference, issue inferred-height
        let c = &parse_candidates(json!({ "building": "church" }), OsmParseOptions::default())
            .candidates[0];
        let h = c.height.as_ref().unwrap();
        assert_eq!(h.value, 15.0);
        assert_eq!(h.method, HeightMethod::TypeInference);
        assert_eq!(h.quality.level, DataQualityLevel::Inferred);
        assert!(h.quality.issues.contains(&DataQualityIssue::InferredHeight));

        // JS Object.prototype names ("constructor", "toString", "__proto__") must not match building types
        for proto_key in ["constructor", "toString", "__proto__"] {
            let cand =
                &parse_candidates(json!({ "building": proto_key }), OsmParseOptions::default())
                    .candidates[0];
            assert!(cand.height.is_none(), "proto_key={proto_key}");
            let legacy =
                &parse_building(json!({ "building": proto_key }), OsmParseOptions::default())
                    .buildings[0];
            assert_eq!(legacy.roof_height, 8.0);
            assert_eq!(legacy.height_quality, HeightQuality::Default);
        }

        // roof:shape=gabled -> explicit
        let c = &parse_candidates(
            json!({ "building": "yes", "height": "9", "roof:shape": "gabled" }),
            OsmParseOptions::default(),
        )
        .candidates[0];
        assert_eq!(c.roof.as_ref().unwrap().shape, RoofShape::Gabled);
        assert_eq!(
            c.roof.as_ref().unwrap().quality.level,
            DataQualityLevel::Explicit
        );

        // roof:shape=unknown vs uncatalogued sawtooth
        let c = &parse_candidates(
            json!({ "building": "yes", "height": "9", "roof:shape": "unknown" }),
            OsmParseOptions::default(),
        )
        .candidates[0];
        assert_eq!(c.roof.as_ref().unwrap().shape, RoofShape::Unknown);
        assert!(
            c.roof
                .as_ref()
                .unwrap()
                .quality
                .issues
                .contains(&DataQualityIssue::UnknownRoof)
        );

        let weird = &parse_candidates(
            json!({ "building": "yes", "height": "9", "roof:shape": "sawtooth" }),
            OsmParseOptions::default(),
        )
        .candidates[0];
        assert_eq!(weird.roof.as_ref().unwrap().shape, RoofShape::Other);
        assert!(weird.roof.as_ref().unwrap().quality.issues.is_empty());

        // roof:height > building height -> ridge_height + assumption; <= -> None
        let above = &parse_candidates(
            json!({ "building": "yes", "height": "9", "roof:shape": "gabled", "roof:height": "12" }),
            OsmParseOptions::default(),
        )
        .candidates[0];
        assert_eq!(above.roof.as_ref().unwrap().ridge_height, Some(12.0));
        assert!(
            above
                .roof
                .as_ref()
                .unwrap()
                .quality
                .assumptions
                .iter()
                .any(|a| a.contains("absolute ridge elevation"))
        );

        let below = &parse_candidates(
            json!({ "building": "yes", "height": "9", "roof:shape": "flat", "roof:height": "4" }),
            OsmParseOptions::default(),
        )
        .candidates[0];
        assert_eq!(below.roof.as_ref().unwrap().ridge_height, None);
        assert!(below.roof.as_ref().unwrap().quality.assumptions.is_empty());

        // building:part=yes -> is_part
        let part = &parse_candidates(
            json!({ "building:part": "yes", "height": "9" }),
            OsmParseOptions::default(),
        )
        .candidates[0];
        assert!(part.is_part);

        // malformed record yields one failure without aborting candidate batch
        let bad = parse_candidates(
            json!({ "building": "house", "height": "about 12" }),
            OsmParseOptions::default(),
        );
        assert!(bad.candidates.is_empty());
        assert_eq!(bad.failures.len(), 1);
        assert!(bad.failures[0].detail().contains("about 12"));

        // degenerate 2-distinct-node ring rejected on candidate path as well
        let degen = parse_overpass_candidates(
            &json!({
                "elements": [
                    node(1, 0.0, 0.0, None),
                    node(2, 0.001, 0.0, None),
                    way(10, &[1, 2, 1, 2, 1], Some(json!({ "building": "yes", "height": "10" })))
                ]
            }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        assert!(degen.candidates.is_empty());
        assert_eq!(degen.failures.len(), 1);
        assert!(degen.failures[0].detail().contains("distinct"));
    }

    #[test]
    fn candidates_and_legacy_vegetation_quality_and_provenance() {
        let r = parse_overpass_candidates(
            &json!({
                "elements": [node(1, 10.0, 50.0, Some(json!({
                    "natural": "tree",
                    "height": "18",
                    "diameter_crown": "10",
                    "leaf_type": "needleleaved"
                })))]
            }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        let v = &r.vegetation[0];
        assert_eq!(v.kind, Some(VegetationKind::Tree));
        assert_eq!(v.crown_diameter_metres, Some(10.0));
        assert_eq!(v.leaf_type, Some(LeafType::Needleleaved));
        let q = v.quality.as_ref().unwrap();
        assert_eq!(q.height.level, DataQualityLevel::Explicit);
        assert_eq!(q.geometry.level, DataQualityLevel::Derived);
        assert!(q.geometry.assumptions[0].contains("radius 5 m"));
        assert!(q.geometry.assumptions[0].contains("diameter_crown"));

        let bare = parse_overpass_candidates(
            &json!({ "elements": [node(1, 0.0, 0.0, Some(json!({ "natural": "tree" })))] }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        let v_bare = &bare.vegetation[0];
        let q_bare = v_bare.quality.as_ref().unwrap();
        assert_eq!(q_bare.height.level, DataQualityLevel::Default);
        assert!(
            q_bare
                .height
                .issues
                .contains(&DataQualityIssue::IncompleteVegetation)
        );
        assert_eq!(q_bare.transmission.level, DataQualityLevel::Inferred);
        assert!(
            q_bare
                .transmission
                .issues
                .contains(&DataQualityIssue::ApproximateTransmission)
        );

        let legacy = parse_overpass_json(
            &json!({ "elements": [node(1, 0.0, 0.0, Some(json!({ "natural": "tree" })))] }),
            &OsmParseOptions::default(),
        )
        .unwrap();
        let v_leg = &legacy.vegetation[0];
        assert_eq!(v_leg.kind, Some(VegetationKind::Tree));
        assert!(
            v_leg
                .quality
                .as_ref()
                .unwrap()
                .transmission
                .issues
                .contains(&DataQualityIssue::ApproximateTransmission)
        );
    }
}
