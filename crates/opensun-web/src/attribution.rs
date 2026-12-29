//! Legal multi-provider attribution credits derived dynamically from active scene [`SourceInfo`] entries.

use opensun_analysis::{SourceInfo, SourceKind, SourceStatus};

const OSM_ATTRIBUTION_LABEL: &str =
    "\u{00a9} OpenStreetMap contributors, data available under the Open Database License (ODbL)";
const OSM_ATTRIBUTION_HREF: &str = "https://www.openstreetmap.org/copyright";

const OVERTURE_ATTRIBUTION_LABEL: &str = "Overture Maps Foundation, overturemaps.org";
const OVERTURE_ATTRIBUTION_HREF: &str = "https://overturemaps.org/";

const CITYJSON_SPECS_HREF: &str = "https://www.cityjson.org/specs/";

const TILEZEN_ATTRIBUTION_LABEL: &str = concat!(
    "AWS Terrain Tiles: full per-tile attribution list (",
    "e.g. \"3DEP data courtesy of the U.S. Geological Survey\", ",
    "\"SRTM data courtesy of the U.S. Geological Survey\", ",
    "\"\u{00a9} Kartverket\", ",
    "\"\u{00a9} Commonwealth of Australia (Geoscience Australia) 2017\", ",
    "\"Contains information licensed under the Open Government Licence \u{2013} Canada\", ",
    "\"\u{00a9} Environment Agency copyright and/or database right 2015\", etc.)"
);
const TILEZEN_ATTRIBUTION_HREF: &str =
    "https://github.com/tilezen/joerd/blob/master/docs/attribution.md";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    pub label: String,
    pub href: String,
}

impl Credit {
    pub fn new(label: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            href: href.into(),
        }
    }
}

/// Build the exact attribution credits for all currently loaded sources.
/// Failed or absent sources contributed no data and are omitted here (reported as failures/status instead).
pub fn build_attribution(sources: &[SourceInfo]) -> Vec<Credit> {
    build_attribution_with_basemap(sources, false)
}

/// Build attribution credits including optional OpenFreeMap Street vector basemap and CHM canopy credits.
pub fn build_attribution_with_basemap(
    sources: &[SourceInfo],
    street_basemap_active: bool,
) -> Vec<Credit> {
    let mut credits = if street_basemap_active {
        vec![
            Credit::new("MapLibre", "https://maplibre.org/"),
            Credit::new("OpenFreeMap (OpenMapTiles)", "https://openfreemap.org/"),
            Credit::new("Licences", "licenses/maplibre-gl-LICENSE.txt"),
        ]
    } else {
        vec![
            Credit::new("MapLibre demo tiles", "https://maplibre.org/"),
            Credit::new(
                "Natural Earth (public domain)",
                "https://www.naturalearthdata.com/",
            ),
            Credit::new("Licences", "licenses/maplibre-gl-LICENSE.txt"),
        ]
    };

    let is_loaded_buildings = |pred: &dyn Fn(&SourceInfo) -> bool| -> bool {
        sources
            .iter()
            .any(|s| s.kind == SourceKind::Buildings && s.status == SourceStatus::Loaded && pred(s))
    };

    let overture_loaded = is_loaded_buildings(&|s| {
        s.provider_id.as_deref() == Some("overture") || s.label.contains("Overture")
    });
    let osm_loaded = street_basemap_active
        || is_loaded_buildings(&|s| {
            s.provider_id.as_deref() == Some("osm") || s.label.contains("OpenStreetMap")
        });

    if overture_loaded {
        credits.push(Credit::new(
            OVERTURE_ATTRIBUTION_LABEL,
            OVERTURE_ATTRIBUTION_HREF,
        ));
        credits.push(Credit::new(OSM_ATTRIBUTION_LABEL, OSM_ATTRIBUTION_HREF));
    } else if osm_loaded {
        credits.push(Credit::new(OSM_ATTRIBUTION_LABEL, OSM_ATTRIBUTION_HREF));
    }

    for s in sources {
        if s.kind == SourceKind::Buildings
            && s.status == SourceStatus::Loaded
            && (s.provider_id.as_deref() == Some("cityjson") || s.label.contains("CityJSON"))
        {
            credits.push(Credit::new(s.licence.clone(), CITYJSON_SPECS_HREF));
        }
        if s.kind == SourceKind::Buildings
            && s.status == SourceStatus::Loaded
            && s.provider_id.as_deref() == Some("canopy-chm")
        {
            credits.push(Credit::new(s.licence.clone(), &s.url));
        }
    }

    let terrarium_loaded = sources.iter().any(|s| {
        s.kind == SourceKind::Terrain
            && s.status == SourceStatus::Loaded
            && (s.provider_id.as_deref() == Some("terrarium")
                || s.label.contains("Terrarium")
                || s.label.contains("AWS Terrain"))
    });
    if terrarium_loaded {
        credits.push(Credit::new(
            TILEZEN_ATTRIBUTION_LABEL,
            TILEZEN_ATTRIBUTION_HREF,
        ));
    }

    credits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bldg_source(provider: &str, label: &str, licence: &str, status: SourceStatus) -> SourceInfo {
        SourceInfo {
            kind: SourceKind::Buildings,
            label: label.to_string(),
            url: "https://example.test".to_string(),
            licence: licence.to_string(),
            status,
            detail: None,
            provider_id: Some(provider.to_string()),
        }
    }

    #[test]
    fn base_attribution_always_includes_maplibre_natural_earth_and_licences() {
        let credits = build_attribution(&[]);
        assert_eq!(credits.len(), 3);
        assert_eq!(credits[0].label, "MapLibre demo tiles");
        assert_eq!(credits[1].label, "Natural Earth (public domain)");
        assert_eq!(credits[2].href, "licenses/maplibre-gl-LICENSE.txt");
    }

    #[test]
    fn overture_credits_both_overture_and_osm_without_duplicating_osm_when_conflated() {
        let ov = bldg_source(
            "overture",
            "Overture Maps buildings",
            "ODbL",
            SourceStatus::Loaded,
        );
        let osm = bldg_source(
            "osm",
            "OpenStreetMap via Overpass",
            "ODbL",
            SourceStatus::Loaded,
        );

        let ov_only = build_attribution(std::slice::from_ref(&ov));
        assert!(
            ov_only
                .iter()
                .any(|c| c.label.contains("Overture Maps Foundation"))
        );
        assert_eq!(
            ov_only
                .iter()
                .filter(|c| c.label.contains("OpenStreetMap contributors"))
                .count(),
            1
        );

        let merged = build_attribution(&[osm, ov]);
        assert!(
            merged
                .iter()
                .any(|c| c.label.contains("Overture Maps Foundation"))
        );
        assert_eq!(
            merged
                .iter()
                .filter(|c| c.label.contains("OpenStreetMap contributors"))
                .count(),
            1
        );
    }

    #[test]
    fn cityjson_and_terrain_and_failed_sources_follow_legal_contract() {
        let cj = bldg_source(
            "cityjson",
            "CityJSON / LoD2 document",
            "CityJSON dataset: Munich LoD2 (per-dataset terms)",
            SourceStatus::Loaded,
        );
        let failed_osm = bldg_source(
            "osm",
            "OpenStreetMap via Overpass",
            "ODbL",
            SourceStatus::Failed,
        );
        let dem = SourceInfo {
            kind: SourceKind::Terrain,
            label: "AWS Terrain Tiles (Mapzen/Terrarium)".to_string(),
            url: "https://example.test".to_string(),
            licence: "Mixed".to_string(),
            status: SourceStatus::Loaded,
            detail: None,
            provider_id: Some("terrarium".to_string()),
        };

        let credits = build_attribution(&[cj, failed_osm, dem]);
        assert!(credits.iter().any(|c| c.label
            == "CityJSON dataset: Munich LoD2 (per-dataset terms)"
            && c.href == "https://www.cityjson.org/specs/"));
        assert!(
            !credits
                .iter()
                .any(|c| c.label.contains("OpenStreetMap contributors")),
            "failed OSM fetch contributed no data and must not be credited"
        );
        assert!(credits.iter().any(|c| c.href.contains("tilezen/joerd")));

        // Bundled synthetic verify scenes (`provider_id: None`) must not claim AWS Terrain Tiles provenance.
        let synthetic_dem = SourceInfo {
            kind: SourceKind::Terrain,
            label: "Synthetic ridge DEM".to_string(),
            url: "n/a — synthetic verify scene".to_string(),
            licence: "n/a".to_string(),
            status: SourceStatus::Loaded,
            detail: None,
            provider_id: None,
        };
        let syn_credits = build_attribution(&[synthetic_dem]);
        assert!(!syn_credits.iter().any(|c| c.href.contains("tilezen/joerd")));
    }
}
