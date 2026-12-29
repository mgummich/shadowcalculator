//! Pure-Rust OpenStreetMap Nominatim & Photon geocoder URL builder and JSON boundary parser.

use opensun_data_model::validate_lon_lat;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_GEOCODER_QUERY_CHARS: usize = 200;
const MAX_GEOCODER_HITS: usize = 5;
const NOMINATIM_SEARCH_BASE: &str =
    "https://nominatim.openstreetmap.org/search?format=jsonv2&limit=5&q=";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeocoderHit {
    pub display_name: String,
    pub lat: f64,
    pub lon: f64,
}

fn percent_encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 2);
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Build a bounded Nominatim JSONv2 search URL, returning `None` if `query` is blank.
pub fn build_nominatim_search_url(query: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bounded: String = trimmed.chars().take(MAX_GEOCODER_QUERY_CHARS).collect();
    Some(format!(
        "{NOMINATIM_SEARCH_BASE}{}",
        percent_encode_query(&bounded)
    ))
}

fn parse_coord_value(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    val.as_f64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|n| n.is_finite())
}

/// Parse either an OpenStreetMap Nominatim JSON array or a Photon GeoJSON `FeatureCollection`.
pub fn parse_geocoder_json(raw_json: &str) -> Result<Vec<GeocoderHit>, String> {
    let doc: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("invalid geocoder JSON: {e}"))?;

    let mut hits = Vec::new();
    if let Some(arr) = doc.as_array() {
        for item in arr {
            if hits.len() >= MAX_GEOCODER_HITS {
                break;
            }
            let Some(lat) = parse_coord_value(item.get("lat")) else {
                continue;
            };
            let Some(lon) = parse_coord_value(item.get("lon")) else {
                continue;
            };
            if validate_lon_lat(lon, lat, "geocoder").is_err() {
                continue;
            }
            let display_name = item
                .get("display_name")
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Unnamed location")
                .to_string();
            hits.push(GeocoderHit {
                display_name,
                lat,
                lon,
            });
        }
        return Ok(hits);
    }

    if let Some(features) = doc.get("features").and_then(Value::as_array) {
        for feat in features {
            if hits.len() >= MAX_GEOCODER_HITS {
                break;
            }
            let Some(coords) = feat
                .pointer("/geometry/coordinates")
                .and_then(Value::as_array)
            else {
                continue;
            };
            if coords.len() < 2 {
                continue;
            }
            let Some(lon) = parse_coord_value(coords.first()) else {
                continue;
            };
            let Some(lat) = parse_coord_value(coords.get(1)) else {
                continue;
            };
            if validate_lon_lat(lon, lat, "geocoder").is_err() {
                continue;
            }
            let props = feat.get("properties");
            let name = props
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let city = props
                .and_then(|p| p.get("city"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let country = props
                .and_then(|p| p.get("country"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let parts: Vec<&str> = [name, city, country]
                .into_iter()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let display_name = if parts.is_empty() {
                format!("{lat:.5}, {lon:.5}")
            } else {
                parts.join(", ")
            };
            hits.push(GeocoderHit {
                display_name,
                lat,
                lon,
            });
        }
        return Ok(hits);
    }

    Err("expected Nominatim JSON array or Photon GeoJSON FeatureCollection".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_encoded_url_and_parses_nominatim_and_photon_responses() {
        let url = build_nominatim_search_url("Marienplatz, München").unwrap();
        assert!(url.contains("Marienplatz%2C+M%C3%BCnchen"));
        assert!(build_nominatim_search_url("   ").is_none());

        let nom = r#"[{"display_name":"Marienplatz, Altstadt, München","lat":"48.137393","lon":"11.575448"},{"display_name":"Bad","lat":"999","lon":"0"}]"#;
        let hits = parse_geocoder_json(nom).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].display_name, "Marienplatz, Altstadt, München");
        assert!((hits[0].lat - 48.137393).abs() < 1e-6);

        let photon = r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[11.5755,48.1374]},"properties":{"name":"Marienplatz","city":"Munich","country":"Germany"}}]}"#;
        let ph_hits = parse_geocoder_json(photon).unwrap();
        assert_eq!(ph_hits.len(), 1);
        assert_eq!(ph_hits[0].display_name, "Marienplatz, Munich, Germany");
    }
}
