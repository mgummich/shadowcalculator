//! Cross-provider `BuildingCandidate` contract invariants tested against real
//! `parse_overpass_candidates`, `parse_overture_buildings`, and `parse_cityjson` outputs.

use crate::fixtures::{osm_square_way_elements, overpass_doc};
use opensun_data_model::{BuildingCandidate, Footprint, HeightMethod};
use opensun_provider_cityjson::{CityJsonParseOptions, parse_cityjson};
use opensun_provider_osm::{OsmParseOptions, parse_overpass_candidates};
use opensun_provider_overture::{OvertureParseOptions, parse_overture_buildings};
use serde_json::json;
use std::collections::BTreeSet;

fn assert_candidate_invariants(provider_label: &str, candidates: &[BuildingCandidate]) {
    let mut ids = BTreeSet::new();
    for c in candidates {
        let source_id = c
            .source
            .source_id
            .as_deref()
            .unwrap_or_else(|| panic!("{provider_label}: candidate missing source_id"));
        let expected_id = format!("{}:{source_id}", c.source.provider);
        assert_eq!(
            c.candidate_id, expected_id,
            "{provider_label}: candidate_id must equal provider:source_id"
        );
        assert!(
            ids.insert(c.candidate_id.clone()),
            "{provider_label}: duplicate candidate_id {}",
            c.candidate_id
        );

        let outer = match &c.footprint {
            Footprint::Polygon(rings) => rings.first().unwrap_or_else(|| {
                panic!("{provider_label}: {} missing outer ring", c.candidate_id)
            }),
            Footprint::MultiPolygon(polys) => polys
                .first()
                .and_then(|rings| rings.first())
                .unwrap_or_else(|| {
                    panic!("{provider_label}: {} missing outer ring", c.candidate_id)
                }),
        };
        assert!(
            outer.len() >= 4,
            "{provider_label}: {} outer ring must be closed with >= 4 positions",
            c.candidate_id
        );
        assert_eq!(
            outer.first(),
            outer.last(),
            "{provider_label}: {} outer ring must close on itself",
            c.candidate_id
        );
        let distinct: BTreeSet<(u64, u64)> = outer
            .iter()
            .map(|p| {
                assert!(p.len() >= 2 && p[0].is_finite() && p[1].is_finite());
                (p[0].to_bits(), p[1].to_bits())
            })
            .collect();
        assert!(
            distinct.len() >= 3,
            "{provider_label}: {} outer ring must contain >= 3 distinct positions",
            c.candidate_id
        );

        assert!(
            c.base_height.is_finite(),
            "{provider_label}: {} base_height must be finite",
            c.candidate_id
        );
        if let Some(h) = &c.height {
            assert_ne!(
                h.method,
                HeightMethod::FallbackConstant,
                "{provider_label}: {} must never emit FallbackConstant",
                c.candidate_id
            );
            assert!(
                h.value.is_finite() && h.value > 0.0,
                "{provider_label}: {} height.value must be finite and > 0",
                c.candidate_id
            );
            assert_eq!(
                h.quality.level,
                h.method.level(),
                "{provider_label}: {} quality.level must equal method.level()",
                c.candidate_id
            );
        }
    }
}

#[test]
fn candidate_invariants_provider_osm_explicit_and_unstated_heights() {
    let explicit_doc = overpass_doc(osm_square_way_elements(
        1,
        &[("building", "yes"), ("height", "12")],
    ));
    let parsed = parse_overpass_candidates(&explicit_doc, &OsmParseOptions::default())
        .expect("osm explicit candidate parse");
    assert_eq!(parsed.candidates.len(), 1);
    assert_candidate_invariants("osm", &parsed.candidates);

    let unstated_doc = overpass_doc(osm_square_way_elements(2, &[("building", "yes")]));
    let parsed_unstated = parse_overpass_candidates(&unstated_doc, &OsmParseOptions::default())
        .expect("osm unstated candidate parse");
    assert_eq!(parsed_unstated.candidates.len(), 1);
    assert_candidate_invariants("osm", &parsed_unstated.candidates);
    assert!(
        parsed_unstated.candidates[0].height.is_none(),
        "provider-osm must not invent a fallback height on BuildingCandidate"
    );
}

#[test]
fn candidate_invariants_provider_overture() {
    let square_geom = json!({
        "type": "Polygon",
        "coordinates": [[
            [11.576, 48.137],
            [11.5761, 48.137],
            [11.5761, 48.1371],
            [11.576, 48.1371],
            [11.576, 48.137]
        ]]
    });
    let records = json!([
        { "id": "gers-1", "geometry": square_geom, "height": 12 },
        { "id": "gers-2", "geometry": square_geom, "num_floors": 4 },
        { "id": "gers-3", "geometry": square_geom }
    ]);
    let parsed = parse_overture_buildings(&records, &OvertureParseOptions::default())
        .expect("overture candidate parse");
    assert_eq!(parsed.candidates.len(), 3);
    assert_candidate_invariants("overture", &parsed.candidates);
    assert!(
        parsed.candidates[2].height.is_none(),
        "provider-overture must not invent a fallback height on BuildingCandidate"
    );
}

#[test]
fn candidate_invariants_provider_cityjson() {
    let doc = json!({
        "type": "CityJSON",
        "version": "1.1",
        "CityObjects": {
            "box-1": {
                "type": "Building",
                "geometry": [{
                    "type": "Solid",
                    "lod": "2",
                    "boundaries": [[[[0, 1, 2, 3]], [[4, 5, 6, 7]]]]
                }]
            }
        },
        "vertices": [
            [0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0],
            [0, 0, 4], [1, 0, 4], [1, 1, 4], [0, 1, 4]
        ],
        "transform": {
            "scale": [0.001, 0.001, 1],
            "translate": [11.576, 48.137, 0]
        }
    });
    let parsed =
        parse_cityjson(&doc, &CityJsonParseOptions::default()).expect("cityjson candidate parse");
    assert_eq!(parsed.candidates.len(), 1);
    assert_candidate_invariants("cityjson", &parsed.candidates);
}
