//! Open municipal LoD2 3D CityJSON / Canopy Height Model catalog URL builders,
//! EU JRC PVGIS endpoint builder, and file-format router helpers.

use opensun_analysis::AnalysisBBox;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogPreset {
    ThreeDBagNetherlands,
    CustomTemplate,
}

impl CatalogPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ThreeDBagNetherlands => "3dbag-nl",
            Self::CustomTemplate => "custom",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "3dbag-nl" => Some(Self::ThreeDBagNetherlands),
            "custom" => Some(Self::CustomTemplate),
            _ => None,
        }
    }
}

/// Resolve a viewport-bounded LoD2 CityJSON or CHM canopy endpoint URL.
/// Custom templates may include `{west}`, `{south}`, `{east}`, `{north}` placeholders.
pub fn resolve_catalog_url(
    preset: CatalogPreset,
    custom_template: &str,
    bbox: AnalysisBBox,
) -> Result<String, String> {
    match preset {
        CatalogPreset::ThreeDBagNetherlands => {
            if !(3.2..=7.4).contains(&bbox.west) || !(50.6..=53.7).contains(&bbox.south) {
                return Err(
                    "3DBAG covers the Netherlands (3.2°E..7.4°E, 50.6°N..53.7°N); move the map into NL or select Custom URL".to_string(),
                );
            }
            Ok(format!(
                "https://api.3dbag.nl/collections/pand/items?bbox={:.6},{:.6},{:.6},{:.6}&limit=40",
                bbox.west, bbox.south, bbox.east, bbox.north
            ))
        }
        CatalogPreset::CustomTemplate => {
            let trimmed = custom_template.trim();
            if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
                return Err("custom catalog URL must start with https:// or http://".to_string());
            }
            Ok(trimmed
                .replace("{west}", &format!("{:.6}", bbox.west))
                .replace("{south}", &format!("{:.6}", bbox.south))
                .replace("{east}", &format!("{:.6}", bbox.east))
                .replace("{north}", &format!("{:.6}", bbox.north)))
        }
    }
}

/// Build EU JRC PVGIS v5.3 `MRcalc` monthly horizontal irradiation & diffuse-ratio JSON endpoint.
pub fn build_pvgis_mrcalc_url(lat: f64, lon: f64) -> String {
    format!(
        "https://re.jrc.ec.europa.eu/api/v5_3/MRcalc?lat={lat:.5}&lon={lon:.5}&horirrad=1&d2g=1&startyear=2020&endyear=2020&outputformat=json"
    )
}

/// Detect whether a JSON payload is a Canopy Height Model (`CanopyHeightGrid` or CHM FeatureCollection).
pub fn is_canopy_json_payload(raw_text: &str) -> bool {
    let head: String = raw_text.chars().take(4096).collect();
    head.contains("\"CanopyHeightGrid\"")
        || head.contains("\"canopy_height_m\"")
        || (head.contains("\"FeatureCollection\"") && head.contains("\"chm\""))
}

/// Detect whether an uploaded text file is a Wavefront `.obj` 3D architectural massing mesh.
pub fn is_wavefront_obj_payload(file_name: &str, raw_text: &str) -> bool {
    if file_name.trim().to_ascii_lowercase().ends_with(".obj") {
        return true;
    }
    let trimmed = raw_text.trim_start();
    !trimmed.starts_with('{')
        && !trimmed.starts_with('[')
        && raw_text
            .lines()
            .take(64)
            .any(|l| l.trim_start().starts_with("v "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_catalog_and_pvgis_urls_and_detects_canopy_or_obj_payloads() {
        let nl_bbox = AnalysisBBox {
            south: 52.005,
            west: 4.355,
            north: 52.012,
            east: 4.365,
        };
        let bag = resolve_catalog_url(CatalogPreset::ThreeDBagNetherlands, "", nl_bbox).unwrap();
        assert!(bag.starts_with("https://api.3dbag.nl/collections/pand/items?bbox="));

        let munich_bbox = AnalysisBBox {
            south: 48.13,
            west: 11.57,
            north: 48.14,
            east: 11.58,
        };
        assert!(resolve_catalog_url(CatalogPreset::ThreeDBagNetherlands, "", munich_bbox).is_err());
        let custom = resolve_catalog_url(
            CatalogPreset::CustomTemplate,
            "https://tiles.example.org/lod2?bbox={west},{south},{east},{north}",
            munich_bbox,
        )
        .unwrap();
        assert!(custom.contains("11.570000,48.130000"));

        let pvgis = build_pvgis_mrcalc_url(48.1372, 11.5756);
        assert!(pvgis.contains("MRcalc?lat=48.13720&lon=11.57560"));

        assert!(is_canopy_json_payload(r#"{"type":"CanopyHeightGrid"}"#));
        assert!(is_wavefront_obj_payload("massing.obj", "v 0 0 0\nf 1 2 3"));
        assert!(!is_wavefront_obj_payload(
            "city.json",
            r#"{"type":"CityJSON"}"#
        ));
    }
}
