//! Trust-boundary validation for raw GeoJSON-like inputs (`serde_json::Value`).

use crate::{
    BuildingObstacle, Failure, Footprint, Geometry, HeightQuality, LeafType, OpenSunResult,
    PhenologyWindow, Position, Source, Transmission, VegetationKind, VegetationObstacle,
    VegetationQuality,
};
use serde_json::Value;
use std::collections::BTreeSet;

fn bad<T>(detail: impl Into<String>) -> OpenSunResult<T> {
    Err(Failure::malformed(detail))
}

/// Extract a trimmed non-empty string from an optional JSON value.
pub fn json_non_blank_str(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

/// Extract a finite `f64` from an optional JSON value.
pub fn json_finite_f64(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|n| n.is_finite())
}

/// Render a JSON scalar or value for human-readable boundary diagnostics without extra quotes on strings.
pub fn json_value_display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn parse_position(v: &Value, at: &str) -> OpenSunResult<Position> {
    let Some(arr) = v.as_array() else {
        return bad(format!("{at}: position must have 2 or 3 numbers"));
    };
    if arr.len() < 2 || arr.len() > 3 {
        return bad(format!("{at}: position must have 2 or 3 numbers"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for c in arr {
        let Some(n) = c.as_f64().filter(|n| n.is_finite()) else {
            return bad(format!("{at}: non-finite coordinate"));
        };
        out.push(n);
    }
    let lon = out[0];
    let lat = out[1];
    if !(-180.0..=180.0).contains(&lon) {
        return bad(format!("{at}: longitude {lon} out of range"));
    }
    if !(-90.0..=90.0).contains(&lat) {
        return bad(format!("{at}: latitude {lat} out of range"));
    }
    Ok(out)
}

fn parse_positions(v: &Value, at: &str) -> OpenSunResult<Vec<Position>> {
    let Some(arr) = v.as_array() else {
        return bad(format!("{at}: expected an array of positions"));
    };
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        out.push(parse_position(item, &format!("{at}[{i}]"))?);
    }
    Ok(out)
}

fn parse_ring(v: &Value, at: &str) -> OpenSunResult<Vec<Position>> {
    let ring = parse_positions(v, at)?;
    if ring.len() < 4 {
        return bad(format!(
            "{at}: ring needs >= 4 positions, got {}",
            ring.len()
        ));
    }
    let first = &ring[0];
    let last = &ring[ring.len() - 1];
    if first != last {
        return bad(format!("{at}: ring is not closed"));
    }
    let mut distinct = BTreeSet::new();
    for p in &ring[..ring.len() - 1] {
        distinct.insert((p[0].to_bits(), p[1].to_bits()));
    }
    if distinct.len() < 3 {
        return bad(format!(
            "{at}: ring needs >= 3 distinct positions, got {}",
            distinct.len()
        ));
    }
    Ok(ring)
}

/// Shared ring validator for Polygon coordinate arrays (used by Overture & world-model validators).
pub fn parse_polygon_rings(v: &Value, at: &str) -> OpenSunResult<Vec<Vec<Position>>> {
    let Some(arr) = v.as_array() else {
        return bad(format!("{at}: polygon needs at least one ring"));
    };
    if arr.is_empty() {
        return bad(format!("{at}: polygon needs at least one ring"));
    }
    let mut rings = Vec::with_capacity(arr.len());
    for (i, r) in arr.iter().enumerate() {
        rings.push(parse_ring(r, &format!("{at}[{i}]"))?);
    }
    Ok(rings)
}

pub fn parse_footprint_value(input: &Value, at: &str) -> OpenSunResult<Footprint> {
    let Some(obj) = input.as_object() else {
        return bad(format!("{at}: expected a GeoJSON geometry object"));
    };
    let gtype = obj.get("type").and_then(Value::as_str);
    let coords = obj.get("coordinates").unwrap_or(&Value::Null);
    match gtype {
        Some("Polygon") => {
            let rings = parse_polygon_rings(coords, &format!("{at}.coordinates"))?;
            Ok(Footprint::Polygon(rings))
        }
        Some("MultiPolygon") => {
            let Some(arr) = coords.as_array() else {
                return bad(format!(
                    "{at}.coordinates: MultiPolygon needs at least one polygon"
                ));
            };
            if arr.is_empty() {
                return bad(format!(
                    "{at}.coordinates: MultiPolygon needs at least one polygon"
                ));
            }
            let mut polys = Vec::with_capacity(arr.len());
            for (i, poly) in arr.iter().enumerate() {
                polys.push(parse_polygon_rings(
                    poly,
                    &format!("{at}.coordinates[{i}]"),
                )?);
            }
            Ok(Footprint::MultiPolygon(polys))
        }
        _ => bad(format!(
            "{at}: unsupported geometry type {}",
            obj.get("type")
                .map(|v| v.to_string())
                .unwrap_or_else(|| "undefined".to_string())
        )),
    }
}

pub fn parse_geometry_value(input: &Value, at: &str) -> OpenSunResult<Geometry> {
    let Some(obj) = input.as_object() else {
        return bad(format!("{at}: expected a GeoJSON geometry object"));
    };
    let coords = obj.get("coordinates").unwrap_or(&Value::Null);
    match obj.get("type").and_then(Value::as_str) {
        Some("Point") => Ok(Geometry::Point(parse_position(
            coords,
            &format!("{at}.coordinates"),
        )?)),
        Some("LineString") => {
            let ps = parse_positions(coords, &format!("{at}.coordinates"))?;
            if ps.len() < 2 {
                return bad(format!("{at}.coordinates: LineString needs >= 2 positions"));
            }
            Ok(Geometry::LineString(ps))
        }
        _ => Ok(parse_footprint_value(input, at)?.to_geometry()),
    }
}

fn parse_source(v: Option<&Value>, at: &str) -> OpenSunResult<Source> {
    let Some(obj) = v.and_then(Value::as_object) else {
        return bad(format!("{at}: missing provenance"));
    };
    let Some(provider) = json_non_blank_str(obj.get("provider")) else {
        return bad(format!("{at}.provider: missing"));
    };
    let Some(source_id) = json_non_blank_str(obj.get("sourceId")) else {
        return bad(format!("{at}.sourceId: missing"));
    };
    Ok(Source {
        provider,
        source_id,
    })
}

fn parse_day_of_year(v: &Value, at: &str) -> OpenSunResult<u16> {
    let Some(n) = v.as_f64().filter(|n| n.is_finite()) else {
        return bad(format!("{at}: day-of-year must be an integer"));
    };
    if n.fract() != 0.0 {
        return bad(format!("{at}: day-of-year must be an integer"));
    }
    if !(1.0..=366.0).contains(&n) {
        return bad(format!(
            "{at}: day-of-year {} out of range 1..366",
            n as i64
        ));
    }
    Ok(n as u16)
}

pub fn parse_building_obstacle(input: &Value) -> OpenSunResult<BuildingObstacle> {
    let Some(obj) = input.as_object() else {
        return bad("building: expected an object");
    };
    let Some(id) = json_non_blank_str(obj.get("id")) else {
        return bad("building.id: missing or blank");
    };
    let footprint = parse_footprint_value(
        obj.get("footprint").unwrap_or(&Value::Null),
        &format!("building[{id}].footprint"),
    )?;
    let Some(base_height) = json_finite_f64(obj.get("baseHeight")) else {
        return bad(format!("building[{id}].baseHeight: missing or non-finite"));
    };
    let Some(roof_height) = json_finite_f64(obj.get("roofHeight")) else {
        return bad(format!("building[{id}].roofHeight: missing or non-finite"));
    };
    if roof_height <= base_height {
        return bad(format!(
            "building[{id}].roofHeight: {roof_height} must exceed baseHeight {base_height}"
        ));
    }
    let Some(hq_str) = obj.get("heightQuality").and_then(Value::as_str) else {
        return bad(format!(
            "building[{id}].heightQuality: missing or unknown (surveyed|explicit|derived|levels|inferred|default)"
        ));
    };
    let Some(height_quality) = HeightQuality::parse(hq_str) else {
        return bad(format!(
            "building[{id}].heightQuality: missing or unknown (surveyed|explicit|derived|levels|inferred|default)"
        ));
    };
    let source = parse_source(obj.get("source"), &format!("building[{id}].source"))?;

    Ok(BuildingObstacle {
        id,
        footprint,
        base_height,
        roof_height,
        height_quality,
        source,
        quality: None,
        height_method: None,
        roof: None,
        conflicts: None,
        merged_from: None,
    })
}

pub fn parse_vegetation_obstacle(
    input: &Value,
    quality_override: Option<VegetationQuality>,
) -> OpenSunResult<VegetationObstacle> {
    let Some(obj) = input.as_object() else {
        return bad("vegetation: expected an object");
    };
    let Some(id) = json_non_blank_str(obj.get("id")) else {
        return bad("vegetation.id: missing or blank");
    };
    let geometry = parse_geometry_value(
        obj.get("geometry").unwrap_or(&Value::Null),
        &format!("vegetation[{id}].geometry"),
    )?;
    let Some(base_height) = json_finite_f64(obj.get("baseHeight")) else {
        return bad(format!(
            "vegetation[{id}].baseHeight: missing or non-finite"
        ));
    };
    let Some(top_height) = json_finite_f64(obj.get("topHeight")) else {
        return bad(format!("vegetation[{id}].topHeight: missing or non-finite"));
    };
    if top_height <= base_height {
        return bad(format!(
            "vegetation[{id}].topHeight: {top_height} must exceed baseHeight {base_height}"
        ));
    }
    let Some(trans_obj) = obj.get("transmission").and_then(Value::as_object) else {
        return bad(format!("vegetation[{id}].transmission: missing"));
    };
    let Some(direct) = json_finite_f64(trans_obj.get("direct")) else {
        return bad(format!(
            "vegetation[{id}].transmission.direct: missing or non-finite"
        ));
    };
    if !(0.0..=1.0).contains(&direct) {
        return bad(format!(
            "vegetation[{id}].transmission.direct: {direct} out of range 0..1"
        ));
    }
    let source = parse_source(obj.get("source"), &format!("vegetation[{id}].source"))?;

    let kind = match obj.get("kind") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str().and_then(VegetationKind::parse) {
            Some(k) => Some(k),
            None => return bad(format!("vegetation[{id}].kind: unknown value {v}")),
        },
    };
    let leaf_type = match obj.get("leafType") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str().and_then(LeafType::parse) {
            Some(lt) => Some(lt),
            None => return bad(format!("vegetation[{id}].leafType: unknown value {v}")),
        },
    };
    let crown_diameter_metres = match obj.get("crownDiameterMetres") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64().filter(|n| n.is_finite() && *n > 0.0) {
            Some(c) => Some(c),
            None => {
                return bad(format!(
                    "vegetation[{id}].crownDiameterMetres: must be a positive finite number"
                ));
            }
        },
    };

    let phenology = match obj.get("phenology") {
        None | Some(Value::Null) => None,
        Some(Value::Object(p)) => {
            let start = p.get("leafOnStart").filter(|v| !v.is_null());
            let end = p.get("leafOnEnd").filter(|v| !v.is_null());
            match (start, end) {
                (None, None) => None,
                (Some(s), Some(e)) => Some(PhenologyWindow {
                    leaf_on_start: parse_day_of_year(
                        s,
                        &format!("vegetation[{id}].phenology.leafOnStart"),
                    )?,
                    leaf_on_end: parse_day_of_year(
                        e,
                        &format!("vegetation[{id}].phenology.leafOnEnd"),
                    )?,
                }),
                _ => {
                    return bad(format!(
                        "vegetation[{id}].phenology: leafOnStart and leafOnEnd must be given together"
                    ));
                }
            }
        }
        Some(_) => return bad(format!("vegetation[{id}].phenology: expected an object")),
    };

    let quality = match quality_override {
        Some(q) => Some(q),
        None => match obj.get("quality") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                serde_json::from_value(v.clone())
                    .map_err(|e| Failure::malformed(format!("vegetation[{id}].quality: {e}")))?,
            ),
        },
    };

    Ok(VegetationObstacle {
        id,
        geometry,
        base_height,
        top_height,
        transmission: Transmission { direct },
        phenology,
        source,
        kind,
        crown_diameter_metres,
        leaf_type,
        quality,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_all_six_height_qualities_incl_derived() {
        for hq in [
            "surveyed", "explicit", "derived", "levels", "inferred", "default",
        ] {
            let v = json!({
                "id": "b1",
                "footprint": {
                    "type": "Polygon",
                    "coordinates": [[[0, 0], [0.001, 0], [0.001, 0.001], [0, 0]]]
                },
                "baseHeight": 0,
                "roofHeight": 10,
                "heightQuality": hq,
                "source": { "provider": "osm", "sourceId": "way/1" }
            });
            let b = parse_building_obstacle(&v).unwrap();
            assert_eq!(b.height_quality.as_str(), hq);
        }
    }

    #[test]
    fn rejects_unclosed_or_degenerate_rings_and_bad_heights() {
        let unclosed = json!({
            "id": "b1",
            "footprint": {
                "type": "Polygon",
                "coordinates": [[[0, 0], [1, 0], [1, 1], [0, 1]]]
            },
            "baseHeight": 0,
            "roofHeight": 10,
            "heightQuality": "explicit",
            "source": { "provider": "osm", "sourceId": "1" }
        });
        assert!(
            parse_building_obstacle(&unclosed)
                .unwrap_err()
                .detail()
                .contains("not closed")
        );

        let two_distinct = json!({
            "id": "b1",
            "footprint": {
                "type": "Polygon",
                "coordinates": [[[0, 0], [1, 0], [0, 0], [0, 0]]]
            },
            "baseHeight": 0,
            "roofHeight": 10,
            "heightQuality": "explicit",
            "source": { "provider": "osm", "sourceId": "1" }
        });
        assert!(
            parse_building_obstacle(&two_distinct)
                .unwrap_err()
                .detail()
                .contains("distinct")
        );
    }

    #[test]
    fn validates_vegetation_phenology_and_descriptive_fields() {
        let veg = json!({
            "id": "v1",
            "geometry": { "type": "Point", "coordinates": [11.5, 48.1] },
            "baseHeight": 0,
            "topHeight": 9,
            "transmission": { "direct": 0.05 },
            "phenology": { "leafOnStart": 300, "leafOnEnd": 110 },
            "source": { "provider": "osm", "sourceId": "node/1" },
            "kind": "tree",
            "crownDiameterMetres": 6,
            "leafType": "broadleaved"
        });
        let parsed = parse_vegetation_obstacle(&veg, None).unwrap();
        assert_eq!(
            parsed.phenology,
            Some(PhenologyWindow {
                leaf_on_start: 300,
                leaf_on_end: 110
            })
        );
        assert_eq!(parsed.kind, Some(VegetationKind::Tree));
        assert_eq!(parsed.crown_diameter_metres, Some(6.0));

        let half_pheno = json!({
            "id": "v1",
            "geometry": { "type": "Point", "coordinates": [11.5, 48.1] },
            "baseHeight": 0,
            "topHeight": 9,
            "transmission": { "direct": 0.05 },
            "phenology": { "leafOnStart": 120 },
            "source": { "provider": "osm", "sourceId": "node/1" }
        });
        assert!(parse_vegetation_obstacle(&half_pheno, None).is_err());
    }
}
