//! Overpass element geometry assembly. Pure; no network, no tag semantics.
//! Returns real rings or human-readable error strings, never fabricated geometry.

use crate::height::Tags;
use opensun_data_model::Position;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct OsmNode {
    pub id: i64,
    pub lat: f64,
    pub lon: f64,
    pub tags: Tags,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OsmWay {
    pub id: i64,
    pub nodes: Vec<i64>,
    pub tags: Tags,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsmRelationMember {
    pub member_type: String,
    pub ref_id: i64,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OsmRelation {
    pub id: i64,
    pub members: Vec<OsmRelationMember>,
    pub tags: Tags,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OsmElement {
    Node(OsmNode),
    Way(OsmWay),
    Relation(OsmRelation),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OsmIndex {
    pub nodes: BTreeMap<i64, OsmNode>,
    pub ways: BTreeMap<i64, OsmWay>,
    pub relations: BTreeMap<i64, OsmRelation>,
}

pub fn index_elements(elements: &[OsmElement]) -> OsmIndex {
    let mut index = OsmIndex::default();
    for element in elements {
        match element {
            OsmElement::Node(n) => {
                index.nodes.insert(n.id, n.clone());
            }
            OsmElement::Way(w) => {
                index.ways.insert(w.id, w.clone());
            }
            OsmElement::Relation(r) => {
                index.relations.insert(r.id, r.clone());
            }
        }
    }
    index
}

/// Resolve node references of a way into `[lon, lat]` positions.
/// Fails if any referenced node is missing or `< 2` nodes exist.
pub fn way_positions(way: &OsmWay, index: &OsmIndex) -> Result<Vec<Position>, String> {
    let mut out = Vec::with_capacity(way.nodes.len());
    for &ref_id in &way.nodes {
        let Some(node) = index.nodes.get(&ref_id) else {
            return Err(format!("way {} references missing node {ref_id}", way.id));
        };
        out.push(vec![node.lon, node.lat]);
    }
    if out.len() < 2 {
        return Err(format!(
            "way {} has {} resolvable node(s)",
            way.id,
            out.len()
        ));
    }
    Ok(out)
}

fn same_pos(a: &[f64], b: &[f64]) -> bool {
    a.len() >= 2 && b.len() >= 2 && a[0] == b[0] && a[1] == b[1]
}

/// Close an open coordinate chain into a linear ring (`>= 4` positions).
pub fn close_ring(line: &[Position], what: &str) -> Result<Vec<Position>, String> {
    if line.is_empty() {
        return Err(format!("{what}: empty ring"));
    }
    let mut ring = line.to_vec();
    if !same_pos(&ring[0], &ring[ring.len() - 1]) {
        let first = ring[0].clone();
        ring.push(first);
    }
    if ring.len() < 4 {
        return Err(format!(
            "{what}: ring has {} positions, needs >= 4",
            ring.len()
        ));
    }
    Ok(ring)
}

/// Stitch multipolygon member ways into closed rings.
/// Members may be split and may run in either direction; matching is by identical endpoint coordinates.
pub fn stitch_rings(lines: &[Vec<Position>], what: &str) -> Result<Vec<Vec<Position>>, String> {
    let mut pending: Vec<Vec<Position>> = lines.to_vec();
    let mut rings = Vec::new();

    while !pending.is_empty() {
        let mut current = pending.remove(0);
        if current.is_empty() {
            return Err(format!("{what}: empty ring"));
        }
        loop {
            if same_pos(&current[0], &current[current.len() - 1]) {
                break;
            }
            let tail = current[current.len() - 1].clone();
            let found = pending
                .iter()
                .position(|l| !l.is_empty() && (same_pos(&l[0], &tail) || same_pos(&l[l.len() - 1], &tail)));
            let Some(idx) = found else {
                return Err(format!(
                    "{what}: ring does not close (open end at {},{})",
                    tail[0], tail[1]
                ));
            };
            let mut next = pending.remove(idx);
            if !same_pos(&next[0], &tail) {
                next.reverse();
            }
            current.extend_from_slice(&next[1..]);
        }
        rings.push(close_ring(&current, what)?);
    }

    Ok(rings)
}

/// Even-odd ray-casting test; ring must be closed. Used to attach holes to outer rings.
pub fn point_in_ring(p: &[f64], ring: &[Position]) -> bool {
    let x = p.first().copied().unwrap_or(0.0);
    let y = p.get(1).copied().unwrap_or(0.0);
    let mut inside = false;
    let n = ring.len();
    if n == 0 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let xi = ring[i].first().copied().unwrap_or(0.0);
        let yi = ring[i].get(1).copied().unwrap_or(0.0);
        let xj = ring[j].first().copied().unwrap_or(0.0);
        let yj = ring[j].get(1).copied().unwrap_or(0.0);
        if (yi > y) != (yj > y) && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Group stitched outer and inner rings into GeoJSON polygon coordinate arrays.
pub fn assemble_polygons(
    outers: Vec<Vec<Position>>,
    inners: Vec<Vec<Position>>,
) -> Vec<Vec<Vec<Position>>> {
    let mut polygons: Vec<Vec<Vec<Position>>> = outers.into_iter().map(|o| vec![o]).collect();
    if polygons.is_empty() {
        return polygons;
    }
    for hole in inners {
        let Some(first) = hole.first() else {
            continue;
        };
        let owner_idx = polygons
            .iter()
            .position(|poly| point_in_ring(first, &poly[0]))
            .unwrap_or(0);
        polygons[owner_idx].push(hole);
    }
    polygons
}
