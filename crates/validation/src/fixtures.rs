//! Shared deterministic scene, candidate, and async-transport builders for validation suites.

use opensun_data_model::{
    BuildingCandidate, BuildingObstacle, DataQualityLevel, DataQualityResult, DataSourceRef,
    Footprint, HeightMethod, HeightQuality, HeightResult, Position, SceneOrigin, Source,
};
use opensun_geometry::{LonLatDeg, PrismShadow, Vec2, enu_to_lon_lat};
use opensun_shadow_cpu::SceneShadows;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::future::Future;
use std::task::{Context, Poll, Waker};

/// Standard Munich-area reference origin used by the data-quality (`DQ-01..DQ-12`) fixtures.
pub const DQ_ORIGIN: SceneOrigin = SceneOrigin {
    lon: 11.576,
    lat: 48.137,
};

const M_PER_DEG_LAT: f64 = 111_320.0;

pub use opensun_solar::days_from_civil;

/// UTC epoch milliseconds for `(year, month 1..=12, day, hour, minute, second)`.
pub fn utc_ms(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8) -> f64 {
    let day_ms = (days_from_civil(year, month, day) as f64) * 86_400_000.0;
    let time_ms =
        (f64::from(hour) * 3_600.0 + f64::from(min) * 60.0 + f64::from(sec)) * 1_000.0;
    day_ms + time_ms
}

/// Axis-aligned closed rectangle `[e0, e1] x [n0, n1]` in the ENU tangent frame of `origin`,
/// projected to WGS84 `[lon, lat]` degrees via `enu_to_lon_lat`.
pub fn enu_rect_ring_deg(
    origin: SceneOrigin,
    e0: f64,
    e1: f64,
    n0: f64,
    n1: f64,
) -> Vec<Position> {
    let origin_ll = LonLatDeg {
        lon: origin.lon,
        lat: origin.lat,
    };
    let corners = [(e0, n0), (e1, n0), (e1, n1), (e0, n1)];
    let mut ring: Vec<Position> = corners
        .into_iter()
        .map(|(e, n)| {
            let p = enu_to_lon_lat(origin_ll, Vec2 { e, n });
            vec![p.lon, p.lat]
        })
        .collect();
    ring.push(ring[0].clone());
    ring
}

/// Axis-aligned square closed ring of `2 * half_size` m centered at `(center_e, center_n)` in `origin`'s ENU frame.
pub fn square_ring_deg(
    origin: SceneOrigin,
    center_e: f64,
    center_n: f64,
    half_size: f64,
) -> Vec<Position> {
    enu_rect_ring_deg(
        origin,
        center_e - half_size,
        center_e + half_size,
        center_n - half_size,
        center_n + half_size,
    )
}

/// Flat-roofed square-footprint building obstacle in the ENU frame of `origin`.
#[allow(clippy::too_many_arguments)]
pub fn square_building(
    origin: SceneOrigin,
    id: &str,
    center_e: f64,
    center_n: f64,
    half_size: f64,
    roof_height: f64,
    base_height: f64,
    height_quality: HeightQuality,
) -> BuildingObstacle {
    BuildingObstacle {
        id: id.to_string(),
        footprint: Footprint::Polygon(vec![square_ring_deg(
            origin, center_e, center_n, half_size,
        )]),
        base_height,
        roof_height,
        height_quality,
        source: Source {
            provider: "reference-fixture".to_string(),
            source_id: id.to_string(),
        },
        quality: None,
        height_method: None,
        roof: None,
        conflicts: None,
        merged_from: None,
    }
}

/// Northernmost `n` coordinate across all shadow polygon vertices in `result`.
pub fn max_shadow_n(result: &SceneShadows) -> f64 {
    let mut max_n = f64::NEG_INFINITY;
    for s in &result.shadows {
        if let PrismShadow::Shadow { pieces } = &s.shadow {
            for piece in pieces {
                for v in piece.outer.iter().chain(piece.holes.iter().flatten()) {
                    max_n = max_n.max(v.n);
                }
            }
        }
    }
    max_n
}

/// Axis-aligned rectangle in metres relative to [`DQ_ORIGIN`], matching `validation/data-quality/helpers.ts`.
pub fn dq_rect(e0: f64, n0: f64, e1: f64, n1: f64) -> Footprint {
    let m_per_deg_lon = M_PER_DEG_LAT * ((DQ_ORIGIN.lat * PI) / 180.0).cos();
    let lon = |e: f64| DQ_ORIGIN.lon + e / m_per_deg_lon;
    let lat = |n: f64| DQ_ORIGIN.lat + n / M_PER_DEG_LAT;
    Footprint::Polygon(vec![vec![
        vec![lon(e0), lat(n0)],
        vec![lon(e1), lat(n0)],
        vec![lon(e1), lat(n1)],
        vec![lon(e0), lat(n1)],
        vec![lon(e0), lat(n0)],
    ]])
}

/// Single-source `DataQualityResult` with no issues or assumptions.
pub fn dq_quality(level: DataQualityLevel, provider: &str, source_id: &str) -> DataQualityResult {
    DataQualityResult {
        level,
        issues: Vec::new(),
        sources: vec![DataSourceRef::new(provider, Some(source_id.to_string()))],
        assumptions: Vec::new(),
    }
}

/// `HeightResult` with quality level derived strictly from `method.level()`.
pub fn dq_height(
    value: f64,
    method: HeightMethod,
    provider: &str,
    source_id: &str,
) -> HeightResult {
    HeightResult {
        value,
        method,
        quality: dq_quality(method.level(), provider, source_id),
    }
}

/// Base `BuildingCandidate` with explicit footprint quality and `base_height = 0.0`.
pub fn dq_candidate(provider: &str, source_id: &str, footprint: Footprint) -> BuildingCandidate {
    BuildingCandidate {
        candidate_id: format!("{provider}:{source_id}"),
        footprint,
        footprint_quality: dq_quality(DataQualityLevel::Explicit, provider, source_id),
        base_height: 0.0,
        height: None,
        roof: None,
        source: DataSourceRef::new(provider, Some(source_id.to_string())),
        cross_refs: Vec::new(),
        is_part: false,
    }
}

/// Build an Overpass node JSON element.
pub fn osm_node(id: i64, lon: f64, lat: f64, tags: Option<&[(&str, &str)]>) -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_string(), json!("node"));
    obj.insert("id".to_string(), json!(id));
    obj.insert("lon".to_string(), json!(lon));
    obj.insert("lat".to_string(), json!(lat));
    if let Some(kv) = tags {
        let mut tmap = Map::new();
        for &(k, v) in kv {
            tmap.insert(k.to_string(), json!(v));
        }
        obj.insert("tags".to_string(), Value::Object(tmap));
    }
    Value::Object(obj)
}

/// Build an Overpass way JSON element.
pub fn osm_way(id: i64, nodes: &[i64], tags: &[(&str, &str)]) -> Value {
    let mut tmap = Map::new();
    for &(k, v) in tags {
        tmap.insert(k.to_string(), json!(v));
    }
    json!({
        "type": "way",
        "id": id,
        "nodes": nodes,
        "tags": Value::Object(tmap),
    })
}

/// Build a closed `(0, 0)–(0.001, 0.001)` square way and its 4 corner nodes.
pub fn osm_square_way_elements(id: i64, tags: &[(&str, &str)]) -> Vec<Value> {
    let n1 = id * 10 + 1;
    let n2 = id * 10 + 2;
    let n3 = id * 10 + 3;
    let n4 = id * 10 + 4;
    vec![
        osm_node(n1, 0.0, 0.0, None),
        osm_node(n2, 0.001, 0.0, None),
        osm_node(n3, 0.001, 0.001, None),
        osm_node(n4, 0.0, 0.001, None),
        osm_way(id, &[n1, n2, n3, n4, n1], tags),
    ]
}

/// Wrap Overpass JSON elements into `{"elements": [...]}`.
pub fn overpass_doc(elements: Vec<Value>) -> Value {
    json!({ "elements": elements })
}

/// Deterministically drive a synchronous-stubbed future to completion without an async runtime dependency.
pub fn block_on_ready<F: Future>(fut: F) -> F::Output {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut fut = std::pin::pin!(fut);
    for _ in 0..64 {
        if let Poll::Ready(val) = fut.as_mut().poll(&mut cx) {
            return val;
        }
    }
    panic!("stubbed validation future did not complete within 64 polls");
}
