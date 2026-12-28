//! Overture Maps buildings theme -> `BuildingCandidate[]`.
//! Pure, deterministic trust-boundary parser with per-record failure isolation.

use opensun_data_model::{
    BuildingCandidate, CrossRef, DataQualityIssue, DataQualityLevel, DataQualityResult,
    DataSourceRef, Failure, HeightMethod, HeightResult, OpenSunResult, RoofResult, RoofShape,
    parse_footprint_value, parse_roof_shape_tag,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PROVIDER: &str = "overture";

const DEFAULT_FLOOR_HEIGHT_M: f64 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OvertureParseOptions {
    /// Metres per storey for `num_floors`. Default `3.0`.
    pub floor_height_metres: f64,
}

impl Default for OvertureParseOptions {
    fn default() -> Self {
        Self {
            floor_height_metres: DEFAULT_FLOOR_HEIGHT_M,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OvertureParseResult {
    pub candidates: Vec<BuildingCandidate>,
    /// One entry per rejected record. Never aborts the batch.
    pub failures: Vec<Failure>,
}

fn finite_num(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|n| n.is_finite())
}

fn non_blank_str(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

fn value_display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn extract_records(input: &Value) -> Result<&[Value], &'static str> {
    if let Some(arr) = input.as_array() {
        return Ok(arr);
    }
    if let Some(obj) = input.as_object()
        && obj.get("type").and_then(Value::as_str) == Some("FeatureCollection")
        && let Some(features) = obj.get("features").and_then(Value::as_array)
    {
        return Ok(features);
    }
    Err("input is neither an array of Overture building rows nor a GeoJSON FeatureCollection")
}

struct NormalizedRecord<'a> {
    id: Option<String>,
    geometry: &'a Value,
    attrs: Map<String, Value>,
}

fn normalize_record(raw: &Value) -> Result<NormalizedRecord<'_>, &'static str> {
    let Some(obj) = raw.as_object() else {
        return Err("record is not an object");
    };

    let nested_props = obj.get("properties").and_then(Value::as_object);
    let mut attrs = nested_props.cloned().unwrap_or_default();
    let is_feature = obj.get("type").and_then(Value::as_str) == Some("Feature");

    for (k, v) in obj {
        if k == "properties" || k == "geometry" {
            continue;
        }
        if is_feature && k == "type" {
            continue;
        }
        attrs.insert(k.clone(), v.clone());
    }

    let id = non_blank_str(obj.get("id"))
        .or_else(|| nested_props.and_then(|p| non_blank_str(p.get("id"))));
    let geometry = obj.get("geometry").unwrap_or(&Value::Null);

    Ok(NormalizedRecord {
        id,
        geometry,
        attrs,
    })
}

/// Normalize Overture `sources[].record_id` values (`w123`, `way/123`, `r123`, `rel/123`,
/// `relation/123`, `n123`, `node/123`) into canonical OSM `kind/id` strings.
pub fn normalise_osm_record_id(record_id: &str) -> Option<String> {
    let s = record_id.trim();
    let prefixes = [
        ("relation", "relation"),
        ("rel", "relation"),
        ("r", "relation"),
        ("way", "way"),
        ("w", "way"),
        ("node", "node"),
        ("n", "node"),
    ];
    for (prefix, canonical) in prefixes {
        if s.len() > prefix.len()
            && s.is_char_boundary(prefix.len())
            && s[..prefix.len()].eq_ignore_ascii_case(prefix)
        {
            let rest = &s[prefix.len()..];
            let digits = rest.strip_prefix('/').unwrap_or(rest);
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(format!("{canonical}/{digits}"));
            }
        }
    }
    None
}

fn cross_refs_from(attrs: &Map<String, Value>) -> Vec<CrossRef> {
    let Some(sources) = attrs.get("sources").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in sources {
        let Some(s) = item.as_object() else {
            continue;
        };
        if s.get("dataset").and_then(Value::as_str) != Some("OpenStreetMap") {
            continue;
        }
        let Some(record_id) = non_blank_str(s.get("record_id")) else {
            continue;
        };
        if let Some(source_id) = normalise_osm_record_id(&record_id) {
            out.push(CrossRef {
                provider: "osm".to_string(),
                source_id,
            });
        }
    }
    out
}

fn data_source_ref(id: &str, attrs: &Map<String, Value>) -> DataSourceRef {
    let dataset = non_blank_str(attrs.get("theme")).unwrap_or_else(|| "buildings".to_string());
    let version = non_blank_str(attrs.get("version")).or_else(|| {
        attrs
            .get("update_time")
            .filter(|v| !v.is_null())
            .map(value_display)
    });
    DataSourceRef {
        provider: PROVIDER.to_string(),
        source_id: Some(id.to_string()),
        dataset: Some(dataset),
        version,
    }
}

struct ResolvedHeight {
    value: f64,
    method: HeightMethod,
    issues: Vec<DataQualityIssue>,
    assumptions: Vec<String>,
}

fn resolve_height(attrs: &Map<String, Value>, floor_height_metres: f64) -> Option<ResolvedHeight> {
    if let Some(height) = finite_num(attrs.get("height")) {
        return Some(ResolvedHeight {
            value: height,
            method: HeightMethod::ExplicitTag,
            issues: Vec::new(),
            assumptions: Vec::new(),
        });
    }

    if let Some(num_floors) = finite_num(attrs.get("num_floors")) {
        return Some(ResolvedHeight {
            value: num_floors * floor_height_metres,
            method: HeightMethod::Levels,
            issues: vec![DataQualityIssue::InferredHeight],
            assumptions: vec![format!(
                "{floor_height_metres} m per storey (num_floors={num_floors})"
            )],
        });
    }

    None
}

fn resolve_roof(
    attrs: &Map<String, Value>,
    height: Option<f64>,
    source: &DataSourceRef,
) -> Option<RoofResult> {
    let raw_shape = non_blank_str(attrs.get("roof_shape"));
    let roof_height = finite_num(attrs.get("roof_height"));
    let ridge_height = match (roof_height, height) {
        (Some(rh), Some(h)) if rh >= h => Some(rh),
        _ => None,
    };

    if raw_shape.is_none() && roof_height.is_none() {
        return None;
    }

    let shape = match &raw_shape {
        Some(s) => parse_roof_shape_tag(s),
        None => RoofShape::Unknown,
    };
    let issues = if raw_shape.is_none() {
        vec![DataQualityIssue::UnknownRoof]
    } else {
        Vec::new()
    };
    let assumptions = if ridge_height.is_some() {
        vec![
            "roof_height read as an absolute ridge elevation; the schema does not state its reference level"
                .to_string(),
        ]
    } else {
        Vec::new()
    };

    Some(RoofResult {
        shape,
        ridge_height,
        quality: DataQualityResult {
            level: if raw_shape.is_some() {
                DataQualityLevel::Explicit
            } else {
                DataQualityLevel::Unknown
            },
            issues,
            sources: vec![source.clone()],
            assumptions,
        },
        faces_3d: Vec::new(),
    })
}

fn parse_record(
    index: usize,
    raw: &Value,
    options: &OvertureParseOptions,
) -> Result<BuildingCandidate, Failure> {
    let at = format!("records[{index}]");
    let normalized =
        normalize_record(raw).map_err(|reason| Failure::malformed_with_source(reason, &at))?;

    let Some(id) = normalized.id else {
        return Err(Failure::malformed_with_source("id: missing or blank", &at));
    };

    if let Some(theme) = normalized.attrs.get("theme")
        && theme.as_str() != Some("buildings")
    {
        return Err(Failure::malformed_with_source(
            format!(
                "theme \"{}\" is not the buildings theme",
                value_display(theme)
            ),
            &id,
        ));
    }

    if let Some(btype) = normalized.attrs.get("type")
        && btype.as_str() != Some("building")
    {
        return Err(Failure::malformed_with_source(
            format!("type \"{}\" is not a building", value_display(btype)),
            &id,
        ));
    }

    let footprint = parse_footprint_value(normalized.geometry, &format!("{id}.geometry"))
        .map_err(|f| Failure::malformed_with_source(f.detail(), &id))?;

    let base_height = finite_num(normalized.attrs.get("min_height")).unwrap_or(0.0);
    let resolved = resolve_height(&normalized.attrs, options.floor_height_metres);

    if let Some(ref h) = resolved
        && h.value <= base_height
    {
        return Err(Failure::malformed_with_source(
            format!(
                "height {} m is not above min_height {base_height} m",
                h.value
            ),
            &id,
        ));
    }

    let source = data_source_ref(&id, &normalized.attrs);

    let height = resolved.map(|h| HeightResult {
        value: h.value,
        method: h.method,
        quality: DataQualityResult {
            level: h.method.level(),
            issues: h.issues,
            sources: vec![source.clone()],
            assumptions: h.assumptions,
        },
    });

    let roof = resolve_roof(&normalized.attrs, height.as_ref().map(|h| h.value), &source);
    let cross_refs = cross_refs_from(&normalized.attrs);

    Ok(BuildingCandidate {
        candidate_id: format!("{PROVIDER}:{id}"),
        footprint,
        footprint_quality: DataQualityResult {
            level: DataQualityLevel::Explicit,
            issues: Vec::new(),
            sources: vec![source.clone()],
            assumptions: Vec::new(),
        },
        base_height,
        height,
        roof,
        source,
        cross_refs,
        is_part: false,
    })
}

/// Parse Overture Maps building rows (JSON array or GeoJSON `FeatureCollection`) into `BuildingCandidate`s.
/// Never applies a fallback building height when neither `height` nor `num_floors` is present.
pub fn parse_overture_buildings(
    input: &Value,
    options: &OvertureParseOptions,
) -> OpenSunResult<OvertureParseResult> {
    let records = extract_records(input).map_err(Failure::malformed)?;

    let mut out = OvertureParseResult {
        candidates: Vec::new(),
        failures: Vec::new(),
    };
    for (index, raw) in records.iter().enumerate() {
        match parse_record(index, raw, options) {
            Ok(candidate) => out.candidates.push(candidate),
            Err(failure) => out.failures.push(failure),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensun_data_model::Footprint;
    use serde_json::json;

    fn square_coords() -> Value {
        json!([
            [0.0, 0.0],
            [0.001, 0.0],
            [0.001, 0.001],
            [0.0, 0.001],
            [0.0, 0.0]
        ])
    }

    fn square_geom() -> Value {
        json!({
            "type": "Polygon",
            "coordinates": [square_coords()]
        })
    }

    fn row(attrs: Value, geometry: Value) -> Value {
        let mut obj = attrs.as_object().cloned().unwrap_or_default();
        obj.insert("geometry".to_string(), geometry);
        Value::Object(obj)
    }

    #[test]
    fn simple_building_explicit_height_and_missing_height() {
        let r = parse_overture_buildings(
            &json!([row(json!({ "id": "08b1234", "height": 12 }), square_geom())]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(r.failures.is_empty());
        let c = &r.candidates[0];
        assert_eq!(c.candidate_id, "overture:08b1234");
        assert_eq!(c.base_height, 0.0);
        let h = c.height.as_ref().unwrap();
        assert_eq!(h.value, 12.0);
        assert_eq!(h.method, HeightMethod::ExplicitTag);
        assert_eq!(h.quality.level, DataQualityLevel::Explicit);
        assert!(h.quality.issues.is_empty());
        assert_eq!(c.footprint_quality.level, DataQualityLevel::Explicit);
        assert_eq!(c.source.provider, "overture");
        assert_eq!(c.source.source_id.as_deref(), Some("08b1234"));

        // missing height -> emitted with height None, no fallback
        let no_h = parse_overture_buildings(
            &json!([row(json!({ "id": "08b_no_h" }), square_geom())]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(no_h.failures.is_empty());
        assert!(no_h.candidates[0].height.is_none());
    }

    #[test]
    fn num_floors_derived_height_default_and_custom_floor_height() {
        let r = parse_overture_buildings(
            &json!([row(
                json!({ "id": "08b_floors", "num_floors": 4 }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        let h = r.candidates[0].height.as_ref().unwrap();
        assert_eq!(h.value, 12.0);
        assert_eq!(h.method, HeightMethod::Levels);
        assert_eq!(h.quality.level, DataQualityLevel::Derived);
        assert_eq!(h.quality.issues, vec![DataQualityIssue::InferredHeight]);
        assert!(h.quality.assumptions[0].contains("num_floors=4"));

        let custom = parse_overture_buildings(
            &json!([row(
                json!({ "id": "08b_floors2", "num_floors": 4 }),
                square_geom()
            )]),
            &OvertureParseOptions {
                floor_height_metres: 2.5,
            },
        )
        .unwrap();
        assert_eq!(custom.candidates[0].height.as_ref().unwrap().value, 10.0);
    }

    #[test]
    fn multipolygon_malformed_and_unsupported_geometries() {
        let multi = json!({
            "type": "MultiPolygon",
            "coordinates": [
                [square_coords()],
                [[[1.0, 0.0], [1.001, 0.0], [1.001, 0.001], [1.0, 0.001], [1.0, 0.0]]]
            ]
        });
        let r = parse_overture_buildings(
            &json!([row(json!({ "id": "08b_multi", "height": 5 }), multi)]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(r.failures.is_empty());
        assert!(matches!(
            r.candidates[0].footprint,
            Footprint::MultiPolygon(_)
        ));

        // malformed geometries fail individually without aborting good records
        let unclosed = json!({
            "type": "Polygon",
            "coordinates": [[[0.0, 0.0], [0.001, 0.0], [0.001, 0.001], [0.0, 0.001]]]
        });
        let two_pos = json!({
            "type": "Polygon",
            "coordinates": [[[0.0, 0.0], [1.0, 1.0]]]
        });
        let out_of_range = json!({
            "type": "Polygon",
            "coordinates": [[[0.0, 0.0], [1.0, 0.0], [1.0, 95.0], [0.0, 1.0], [0.0, 0.0]]]
        });
        let batch = parse_overture_buildings(
            &json!([
                row(json!({ "id": "bad1", "height": 5 }), unclosed),
                row(json!({ "id": "bad2", "height": 5 }), two_pos),
                row(json!({ "id": "bad3", "height": 5 }), out_of_range),
                row(json!({ "id": "good", "height": 5 }), square_geom())
            ]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert_eq!(batch.candidates.len(), 1);
        assert_eq!(batch.candidates[0].candidate_id, "overture:good");
        assert_eq!(batch.failures.len(), 3);
        assert!(
            batch
                .failures
                .iter()
                .all(|f| f.kind_str() == "malformed-input")
        );

        // Point / LineString rejected naming geometry type
        let pt = json!({ "type": "Point", "coordinates": [0.0, 0.0] });
        let ln = json!({ "type": "LineString", "coordinates": [[0.0, 0.0], [1.0, 1.0]] });
        let unsup = parse_overture_buildings(
            &json!([
                row(json!({ "id": "pt", "height": 5 }), pt),
                row(json!({ "id": "ln", "height": 5 }), ln)
            ]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(unsup.candidates.is_empty());
        assert!(unsup.failures[0].detail().contains("Point"));
        assert!(unsup.failures[1].detail().contains("LineString"));
    }

    #[test]
    fn osm_source_cross_refs_and_normaliser() {
        assert_eq!(normalise_osm_record_id("w123"), Some("way/123".to_string()));
        assert_eq!(
            normalise_osm_record_id("way/456"),
            Some("way/456".to_string())
        );
        assert_eq!(
            normalise_osm_record_id("r789"),
            Some("relation/789".to_string())
        );
        assert_eq!(
            normalise_osm_record_id("rel/789"),
            Some("relation/789".to_string())
        );
        assert_eq!(
            normalise_osm_record_id("relation/789"),
            Some("relation/789".to_string())
        );
        assert_eq!(normalise_osm_record_id("n42"), Some("node/42".to_string()));
        assert_eq!(
            normalise_osm_record_id("node/42"),
            Some("node/42".to_string())
        );
        assert_eq!(normalise_osm_record_id("abc"), None);

        let r = parse_overture_buildings(
            &json!([row(
                json!({
                    "id": "08b_src",
                    "height": 5,
                    "sources": [
                        { "property": "height", "dataset": "OpenStreetMap", "record_id": "w123" },
                        { "property": "geometry", "dataset": "OpenStreetMap", "record_id": "way/456" },
                        { "property": "geometry", "dataset": "OpenStreetMap", "record_id": "r789" },
                        { "property": "geometry", "dataset": "OpenStreetMap", "record_id": "rel/101" },
                        { "property": "geometry", "dataset": "OpenStreetMap", "record_id": "n202" },
                        { "property": "height", "dataset": "Microsoft ML Buildings", "record_id": "abc" }
                    ]
                }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert_eq!(
            r.candidates[0].cross_refs,
            vec![
                CrossRef {
                    provider: "osm".to_string(),
                    source_id: "way/123".to_string()
                },
                CrossRef {
                    provider: "osm".to_string(),
                    source_id: "way/456".to_string()
                },
                CrossRef {
                    provider: "osm".to_string(),
                    source_id: "relation/789".to_string()
                },
                CrossRef {
                    provider: "osm".to_string(),
                    source_id: "relation/101".to_string()
                },
                CrossRef {
                    provider: "osm".to_string(),
                    source_id: "node/202".to_string()
                },
            ]
        );

        let no_osm = parse_overture_buildings(
            &json!([row(
                json!({
                    "id": "08b_no_src",
                    "height": 5,
                    "sources": [{ "property": "height", "dataset": "Microsoft", "record_id": "x" }]
                }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(no_osm.candidates[0].cross_refs.is_empty());
    }

    #[test]
    fn container_errors_min_height_feature_collection_and_theme_type_guards() {
        assert!(parse_overture_buildings(&Value::Null, &OvertureParseOptions::default()).is_err());
        assert!(
            parse_overture_buildings(&json!("garbage"), &OvertureParseOptions::default()).is_err()
        );
        let err =
            parse_overture_buildings(&json!({}), &OvertureParseOptions::default()).unwrap_err();
        assert_eq!(err.kind_str(), "malformed-input");

        // height <= min_height rejected
        let inv = parse_overture_buildings(
            &json!([row(
                json!({ "id": "bad_h", "height": 5, "min_height": 9 }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(inv.candidates.is_empty());
        assert_eq!(inv.failures.len(), 1);
        assert!(inv.failures[0].detail().contains("min_height"));

        // FeatureCollection: envelope "type": "Feature" must not clobber properties.type
        let fc = json!({
            "type": "FeatureCollection",
            "features": [
                {
                    "type": "Feature",
                    "geometry": square_geom(),
                    "properties": { "id": "08b_feat", "height": 7, "theme": "buildings", "type": "building" }
                },
                {
                    "type": "Feature",
                    "geometry": square_geom(),
                    "properties": { "id": "08b_feat_no_type", "height": 8 }
                },
                {
                    "type": "Feature",
                    "geometry": square_geom(),
                    "properties": { "id": "08b_part_feat", "height": 8, "type": "part" }
                }
            ]
        });
        let r_fc = parse_overture_buildings(&fc, &OvertureParseOptions::default()).unwrap();
        assert_eq!(r_fc.candidates.len(), 2);
        assert_eq!(r_fc.candidates[0].candidate_id, "overture:08b_feat");
        assert_eq!(r_fc.candidates[0].height.as_ref().unwrap().value, 7.0);
        assert_eq!(r_fc.candidates[1].candidate_id, "overture:08b_feat_no_type");
        assert_eq!(r_fc.failures.len(), 1);
        assert!(r_fc.failures[0].detail().contains("not a building"));

        // wrong theme or type rejected
        let wrong = parse_overture_buildings(
            &json!([
                row(
                    json!({ "id": "not_a_building", "theme": "buildings", "type": "part" }),
                    square_geom()
                ),
                row(
                    json!({ "id": "wrong_theme", "theme": "places", "type": "building" }),
                    square_geom()
                )
            ]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(wrong.candidates.is_empty());
        assert!(wrong.failures[0].detail().contains("not a building"));
        assert!(
            wrong.failures[1]
                .detail()
                .contains("not the buildings theme")
        );

        // missing or blank id rejected
        let blank_ids = parse_overture_buildings(
            &json!([
                row(json!({ "height": 5 }), square_geom()),
                row(json!({ "id": "  ", "height": 5 }), square_geom())
            ]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(blank_ids.candidates.is_empty());
        assert_eq!(blank_ids.failures.len(), 2);
    }

    #[test]
    fn roof_shape_and_ridge_height_handling() {
        let gabled = parse_overture_buildings(
            &json!([row(
                json!({ "id": "r1", "height": 10, "roof_shape": "gabled", "roof_height": 13 }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        let roof1 = gabled.candidates[0].roof.as_ref().unwrap();
        assert_eq!(roof1.shape, RoofShape::Gabled);
        assert_eq!(roof1.ridge_height, Some(13.0));
        assert_eq!(roof1.quality.level, DataQualityLevel::Explicit);
        assert!(roof1.quality.issues.is_empty());
        assert_eq!(
            roof1.quality.assumptions,
            vec![
                "roof_height read as an absolute ridge elevation; the schema does not state its reference level"
                    .to_string()
            ]
        );

        let eq_ridge = parse_overture_buildings(
            &json!([row(
                json!({ "id": "r_eq", "height": 10, "roof_shape": "flat", "roof_height": 10 }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert_eq!(
            eq_ridge.candidates[0].roof.as_ref().unwrap().ridge_height,
            Some(10.0)
        );

        let weird = parse_overture_buildings(
            &json!([row(
                json!({ "id": "r2", "height": 10, "roof_shape": "sawtooth" }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert_eq!(
            weird.candidates[0].roof.as_ref().unwrap().shape,
            RoofShape::Other
        );

        let low_ridge = parse_overture_buildings(
            &json!([row(
                json!({ "id": "r3", "height": 10, "roof_shape": "flat", "roof_height": 5 }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert_eq!(
            low_ridge.candidates[0].roof.as_ref().unwrap().ridge_height,
            None
        );

        let no_roof = parse_overture_buildings(
            &json!([row(json!({ "id": "r4", "height": 10 }), square_geom())]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        assert!(no_roof.candidates[0].roof.is_none());

        let height_only = parse_overture_buildings(
            &json!([row(
                json!({ "id": "r5", "height": 10, "roof_height": 12 }),
                square_geom()
            )]),
            &OvertureParseOptions::default(),
        )
        .unwrap();
        let roof5 = height_only.candidates[0].roof.as_ref().unwrap();
        assert_eq!(roof5.shape, RoofShape::Unknown);
        assert_eq!(roof5.ridge_height, Some(12.0));
        assert_eq!(roof5.quality.level, DataQualityLevel::Unknown);
        assert_eq!(roof5.quality.issues, vec![DataQualityIssue::UnknownRoof]);
    }
}
