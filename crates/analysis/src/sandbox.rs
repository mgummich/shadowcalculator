//! Interactive "What-If" Digital Twin Sandbox mutations and pure-Rust Wavefront `.obj` 3D massing importer.
//!
//! All user-authored or user-modified obstacles carry explicit `"user-sandbox"` provenance so
//! hypothetical design edits are never confused with surveyed municipal geodata.

use crate::conflate::no_conflation_metrics;
use crate::scene_load::{
    LoadedScene, SceneTimingsMs, SourceInfo, SourceKind, SourceStatus, zero_height_quality_counts,
};
use opensun_data_model::{
    BuildingObstacle, BuildingQuality, DataQualityIssue, DataQualityLevel, DataSourceRef, Failure,
    Footprint, Geometry, HeightMethod, HeightQuality, LeafType, OpenSunResult, PhenologyWindow,
    Position, RoofResult, RoofShape, Scene, SceneOrigin, Source, Transmission, VegetationKind,
    VegetationObstacle, VegetationQuality, data_quality, validate_lon_lat,
};
use opensun_geometry::{LonLatDeg, Vec2, enu_to_lon_lat, signed_area};
use std::collections::BTreeMap;
use std::f64::consts::PI;

pub const SANDBOX_PROVIDER_ID: &str = "user-sandbox";
pub const SANDBOX_LABEL: &str = "Digital Twin Sandbox (user-edited 3D geometry)";
const MAX_OBJ_BYTES: usize = 4 * 1024 * 1024;
const METRES_PER_DEGREE_LAT: f64 = 111_320.0;

#[derive(Debug, Clone, PartialEq)]
pub struct SandboxBuildingSpec {
    pub id: Option<String>,
    pub lon: f64,
    pub lat: f64,
    pub width_metres: f64,
    pub depth_metres: f64,
    pub azimuth_deg: f64,
    pub eaves_height_metres: f64,
    /// Optional gabled ridge height (`> eaves_height_metres`), generating surveyed-format 3D `faces_3d`.
    pub ridge_height_metres: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SandboxTreeSpec {
    pub id: Option<String>,
    pub lon: f64,
    pub lat: f64,
    pub height_metres: f64,
    pub crown_diameter_metres: f64,
    pub deciduous: bool,
}

fn empty_scene_at(origin: SceneOrigin) -> LoadedScene {
    LoadedScene {
        scene: Scene {
            origin,
            buildings: Vec::new(),
            vegetation: Vec::new(),
            terrain: None,
        },
        candidates: Vec::new(),
        terrain: None,
        building_count: 0,
        vegetation_count: 0,
        height_quality: zero_height_quality_counts(),
        sources: Vec::new(),
        terrain_ref: None,
        terrain_quality: None,
        metrics: no_conflation_metrics(),
        conflict_count: 0,
        rejected_by_provider: BTreeMap::new(),
        failures: Vec::new(),
        timings_ms: SceneTimingsMs {
            buildings: 0.0,
            terrain: 0.0,
            total: 0.0,
        },
    }
}

fn refresh_sandbox_metadata(loaded: &mut LoadedScene, note: String) {
    loaded.scene.buildings.sort_by(|a, b| a.id.cmp(&b.id));
    loaded.scene.vegetation.sort_by(|a, b| a.id.cmp(&b.id));
    loaded.building_count = loaded.scene.buildings.len();
    loaded.vegetation_count = loaded.scene.vegetation.len();

    let mut counts = zero_height_quality_counts();
    for b in &loaded.scene.buildings {
        if let Some(slot) = counts.get_mut(b.height_quality.as_str()) {
            *slot += 1;
        }
    }
    loaded.height_quality = counts;

    loaded
        .sources
        .retain(|s| s.provider_id.as_deref() != Some(SANDBOX_PROVIDER_ID));
    let has_sandbox = loaded
        .scene
        .buildings
        .iter()
        .any(|b| b.source.provider == SANDBOX_PROVIDER_ID)
        || loaded
            .scene
            .vegetation
            .iter()
            .any(|v| v.source.provider == SANDBOX_PROVIDER_ID);
    if has_sandbox {
        loaded.sources.push(SourceInfo {
            kind: SourceKind::Buildings,
            label: SANDBOX_LABEL.to_string(),
            url: "n/a — user sandbox edit".to_string(),
            licence: "User-supplied design study".to_string(),
            status: SourceStatus::Loaded,
            detail: Some(note),
            provider_id: Some(SANDBOX_PROVIDER_ID.to_string()),
        });
    }
}

/// Override an existing building's height above its `base_height`, recording `"user-sandbox"`
/// provenance and clearing pre-existing 3D roof faces so eaves and roof stay consistent.
pub fn override_building_height(
    loaded: &LoadedScene,
    building_id: &str,
    height_above_base_metres: f64,
) -> OpenSunResult<LoadedScene> {
    if !height_above_base_metres.is_finite() || !(0.5..=1_000.0).contains(&height_above_base_metres)
    {
        return Err(Failure::malformed(format!(
            "building height override must be finite in [0.5, 1000] m, got {height_above_base_metres}"
        )));
    }
    let mut next = loaded.clone();
    let Some(b) = next
        .scene
        .buildings
        .iter_mut()
        .find(|b| b.id == building_id)
    else {
        return Err(Failure::malformed(format!(
            "building `{building_id}` not found in active scene"
        )));
    };

    let src_ref = DataSourceRef::new(SANDBOX_PROVIDER_ID, Some(b.id.clone()));
    b.roof_height = b.base_height + height_above_base_metres;
    b.height_quality = HeightQuality::Explicit;
    b.height_method = Some(HeightMethod::ExplicitTag);
    b.source = Source {
        provider: SANDBOX_PROVIDER_ID.to_string(),
        source_id: b.id.clone(),
    };
    if let Some(roof) = &mut b.roof {
        roof.faces_3d.clear();
        roof.ridge_height = None;
        roof.shape = RoofShape::Flat;
    }
    let assumption =
        format!("user sandbox override: height set to {height_above_base_metres:.2} m above base");
    b.quality = Some(BuildingQuality {
        footprint: b
            .quality
            .as_ref()
            .map(|q| q.footprint.clone())
            .unwrap_or_else(|| {
                data_quality(DataQualityLevel::Explicit, src_ref.clone(), vec![], vec![])
            }),
        height: data_quality(
            DataQualityLevel::Explicit,
            src_ref,
            vec![],
            vec![assumption.clone()],
        ),
        roof: None,
    });

    refresh_sandbox_metadata(&mut next, assumption);
    Ok(next)
}

/// Remove a building or vegetation obstacle by ID for demolition / tree-clearing studies.
pub fn remove_scene_obstacle(
    loaded: &LoadedScene,
    obstacle_id: &str,
) -> OpenSunResult<LoadedScene> {
    let mut next = loaded.clone();
    let prev_b = next.scene.buildings.len();
    let prev_v = next.scene.vegetation.len();
    next.scene.buildings.retain(|b| b.id != obstacle_id);
    next.scene.vegetation.retain(|v| v.id != obstacle_id);
    if next.scene.buildings.len() == prev_b && next.scene.vegetation.len() == prev_v {
        return Err(Failure::malformed(format!(
            "obstacle `{obstacle_id}` not found in active scene"
        )));
    }
    refresh_sandbox_metadata(&mut next, format!("removed obstacle {obstacle_id}"));
    Ok(next)
}

/// Add a proposed rectangular or gabled-roof building at `(spec.lon, spec.lat)`.
pub fn add_sandbox_building(
    base: Option<&LoadedScene>,
    spec: &SandboxBuildingSpec,
    _fallback_origin: SceneOrigin,
) -> OpenSunResult<LoadedScene> {
    validate_lon_lat(spec.lon, spec.lat, "sandboxBuilding")?;
    if !spec.width_metres.is_finite() || !(1.0..=500.0).contains(&spec.width_metres) {
        return Err(Failure::malformed(format!(
            "width_metres must be in [1, 500], got {}",
            spec.width_metres
        )));
    }
    if !spec.depth_metres.is_finite() || !(1.0..=500.0).contains(&spec.depth_metres) {
        return Err(Failure::malformed(format!(
            "depth_metres must be in [1, 500], got {}",
            spec.depth_metres
        )));
    }
    if !spec.azimuth_deg.is_finite() {
        return Err(Failure::malformed("azimuth_deg must be finite"));
    }
    if !spec.eaves_height_metres.is_finite() || !(0.5..=1_000.0).contains(&spec.eaves_height_metres)
    {
        return Err(Failure::malformed(format!(
            "eaves_height_metres must be in [0.5, 1000], got {}",
            spec.eaves_height_metres
        )));
    }
    if let Some(rh) = spec.ridge_height_metres
        && (!rh.is_finite() || rh <= spec.eaves_height_metres || rh > 1_000.0)
    {
        return Err(Failure::malformed(format!(
            "ridge_height_metres ({rh}) must exceed eaves_height_metres ({})",
            spec.eaves_height_metres
        )));
    }

    let mut next = match base {
        Some(prev) => prev.clone(),
        None => empty_scene_at(SceneOrigin {
            lon: spec.lon,
            lat: spec.lat,
        }),
    };

    let center_ll = LonLatDeg {
        lon: spec.lon,
        lat: spec.lat,
    };
    let az = spec.azimuth_deg.to_radians();
    let sin_a = az.sin();
    let cos_a = az.cos();
    let rot = |lx: f64, ly: f64| -> LonLatDeg {
        let e = lx * cos_a + ly * sin_a;
        let n = -lx * sin_a + ly * cos_a;
        enu_to_lon_lat(center_ll, Vec2 { e, n })
    };

    let hw = 0.5 * spec.width_metres;
    let hd = 0.5 * spec.depth_metres;
    let sw = rot(-hw, -hd);
    let se = rot(hw, -hd);
    let ne = rot(hw, hd);
    let nw = rot(-hw, hd);

    let id = spec
        .id
        .clone()
        .unwrap_or_else(|| format!("sandbox:bldg-{}", next.scene.buildings.len() + 1));
    let src_ref = DataSourceRef::new(SANDBOX_PROVIDER_ID, Some(id.clone()));

    let roof = spec.ridge_height_metres.map(|ridge_h| {
        let rw = rot(-hw, 0.0);
        let re = rot(hw, 0.0);
        let eaves = spec.eaves_height_metres;
        RoofResult {
            shape: RoofShape::Gabled,
            ridge_height: Some(ridge_h),
            quality: data_quality(
                DataQualityLevel::Explicit,
                src_ref.clone(),
                vec![],
                vec!["user-authored 3D gabled roof".to_string()],
            ),
            faces_3d: vec![
                vec![vec![
                    vec![sw.lon, sw.lat, eaves],
                    vec![se.lon, se.lat, eaves],
                    vec![re.lon, re.lat, ridge_h],
                    vec![rw.lon, rw.lat, ridge_h],
                    vec![sw.lon, sw.lat, eaves],
                ]],
                vec![vec![
                    vec![ne.lon, ne.lat, eaves],
                    vec![nw.lon, nw.lat, eaves],
                    vec![rw.lon, rw.lat, ridge_h],
                    vec![re.lon, re.lat, ridge_h],
                    vec![ne.lon, ne.lat, eaves],
                ]],
            ],
        }
    });

    let building = BuildingObstacle {
        id: id.clone(),
        footprint: Footprint::Polygon(vec![vec![
            vec![sw.lon, sw.lat],
            vec![se.lon, se.lat],
            vec![ne.lon, ne.lat],
            vec![nw.lon, nw.lat],
            vec![sw.lon, sw.lat],
        ]]),
        base_height: 0.0,
        roof_height: spec.eaves_height_metres,
        height_quality: HeightQuality::Explicit,
        source: Source {
            provider: SANDBOX_PROVIDER_ID.to_string(),
            source_id: id.clone(),
        },
        quality: Some(BuildingQuality {
            footprint: data_quality(
                DataQualityLevel::Explicit,
                src_ref.clone(),
                vec![],
                vec!["user-authored sandbox footprint".to_string()],
            ),
            height: data_quality(
                DataQualityLevel::Explicit,
                src_ref,
                vec![],
                vec!["user-authored sandbox height".to_string()],
            ),
            roof: roof.as_ref().map(|r| r.quality.clone()),
        }),
        height_method: Some(HeightMethod::ExplicitTag),
        roof,
        conflicts: None,
        merged_from: None,
    };

    next.scene.buildings.retain(|b| b.id != id);
    next.scene.buildings.push(building);
    refresh_sandbox_metadata(&mut next, format!("added proposed building {id}"));
    Ok(next)
}

/// Add a proposed deciduous or evergreen tree at `(spec.lon, spec.lat)`.
pub fn add_sandbox_tree(
    base: Option<&LoadedScene>,
    spec: &SandboxTreeSpec,
    _fallback_origin: SceneOrigin,
) -> OpenSunResult<LoadedScene> {
    validate_lon_lat(spec.lon, spec.lat, "sandboxTree")?;
    if !spec.height_metres.is_finite() || !(1.0..=120.0).contains(&spec.height_metres) {
        return Err(Failure::malformed(format!(
            "tree height_metres must be in [1, 120], got {}",
            spec.height_metres
        )));
    }
    if !spec.crown_diameter_metres.is_finite()
        || !(1.0..=80.0).contains(&spec.crown_diameter_metres)
    {
        return Err(Failure::malformed(format!(
            "crown_diameter_metres must be in [1, 80], got {}",
            spec.crown_diameter_metres
        )));
    }

    let mut next = match base {
        Some(prev) => prev.clone(),
        None => empty_scene_at(SceneOrigin {
            lon: spec.lon,
            lat: spec.lat,
        }),
    };

    let radius_m = 0.5 * spec.crown_diameter_metres;
    let d_lat = radius_m / METRES_PER_DEGREE_LAT;
    let d_lon = d_lat / spec.lat.to_radians().cos().abs().max(1e-4);
    let mut ring: Vec<Position> = Vec::with_capacity(13);
    for i in 0..12 {
        let angle = (2.0 * PI * (i as f64)) / 12.0;
        ring.push(vec![
            spec.lon + d_lon * angle.cos(),
            spec.lat + d_lat * angle.sin(),
        ]);
    }
    ring.push(ring[0].clone());

    let id = spec
        .id
        .clone()
        .unwrap_or_else(|| format!("sandbox:tree-{}", next.scene.vegetation.len() + 1));
    let src_ref = DataSourceRef::new(SANDBOX_PROVIDER_ID, Some(id.clone()));
    let phenology = if spec.deciduous {
        Some(if spec.lat >= 0.0 {
            PhenologyWindow {
                leaf_on_start: 121,
                leaf_on_end: 305,
            }
        } else {
            PhenologyWindow {
                leaf_on_start: 305,
                leaf_on_end: 121,
            }
        })
    } else {
        None
    };

    let veg = VegetationObstacle {
        id: id.clone(),
        geometry: Geometry::Polygon(vec![ring]),
        base_height: 0.0,
        top_height: spec.height_metres,
        transmission: Transmission {
            direct: if spec.deciduous { 0.05 } else { 0.03 },
        },
        phenology,
        source: Source {
            provider: SANDBOX_PROVIDER_ID.to_string(),
            source_id: id.clone(),
        },
        kind: Some(VegetationKind::Tree),
        crown_diameter_metres: Some(spec.crown_diameter_metres),
        leaf_type: Some(if spec.deciduous {
            LeafType::Broadleaved
        } else {
            LeafType::Needleleaved
        }),
        quality: Some(VegetationQuality {
            geometry: data_quality(DataQualityLevel::Explicit, src_ref.clone(), vec![], vec![]),
            height: data_quality(DataQualityLevel::Explicit, src_ref.clone(), vec![], vec![]),
            transmission: data_quality(
                DataQualityLevel::Default,
                src_ref,
                vec![DataQualityIssue::ApproximateTransmission],
                vec!["sandbox tree canopy transmission".to_string()],
            ),
        }),
    };

    next.scene.vegetation.retain(|v| v.id != id);
    next.scene.vegetation.push(veg);
    refresh_sandbox_metadata(&mut next, format!("added proposed tree {id}"));
    Ok(next)
}

fn convex_hull_2d(mut pts: Vec<Vec2>) -> Vec<Vec2> {
    pts.sort_by(|a, b| a.e.total_cmp(&b.e).then_with(|| a.n.total_cmp(&b.n)));
    pts.dedup_by(|a, b| (a.e - b.e).abs() < 1e-6 && (a.n - b.n).abs() < 1e-6);
    if pts.len() <= 2 {
        return pts;
    }
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a.e - o.e) * (b.n - o.n) - (a.n - o.n) * (b.e - o.e);
    let mut lower: Vec<Vec2> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<Vec2> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Import a Wavefront `.obj` 3D architectural massing mesh (`v east north up` in metres, `f ...`)
/// anchored at `anchor` into a [`BuildingObstacle`] with exact 3D `faces_3d` surfaces.
pub fn import_obj_massing(
    base: Option<&LoadedScene>,
    obj_text: &str,
    anchor: SceneOrigin,
    custom_id: Option<&str>,
) -> OpenSunResult<LoadedScene> {
    validate_lon_lat(anchor.lon, anchor.lat, "objAnchor")?;
    if obj_text.len() > MAX_OBJ_BYTES {
        return Err(Failure::malformed("OBJ file exceeds 4 MiB massing limit"));
    }

    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut faces: Vec<Vec<usize>> = Vec::new();

    for (line_no, raw_line) in obj_text.lines().enumerate() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("v") => {
                let Some(xs) = parts.next() else {
                    return Err(Failure::malformed(format!(
                        "OBJ line {}: incomplete vertex",
                        line_no + 1
                    )));
                };
                let Some(ys) = parts.next() else {
                    return Err(Failure::malformed(format!(
                        "OBJ line {}: incomplete vertex",
                        line_no + 1
                    )));
                };
                let Some(zs) = parts.next() else {
                    return Err(Failure::malformed(format!(
                        "OBJ line {}: incomplete vertex",
                        line_no + 1
                    )));
                };
                let x: f64 = xs
                    .parse()
                    .map_err(|_| Failure::malformed(format!("OBJ line {}: bad x", line_no + 1)))?;
                let y: f64 = ys
                    .parse()
                    .map_err(|_| Failure::malformed(format!("OBJ line {}: bad y", line_no + 1)))?;
                let z: f64 = zs
                    .parse()
                    .map_err(|_| Failure::malformed(format!("OBJ line {}: bad z", line_no + 1)))?;
                if !x.is_finite()
                    || !y.is_finite()
                    || !z.is_finite()
                    || x.abs() > 5_000.0
                    || y.abs() > 5_000.0
                    || !(-100.0..=1_500.0).contains(&z)
                {
                    return Err(Failure::malformed(format!(
                        "OBJ line {}: vertex [{x}, {y}, {z}] outside [-5000..5000, -100..1500] m bounds",
                        line_no + 1
                    )));
                }
                verts.push([x, y, z]);
            }
            Some("f") => {
                let mut indices = Vec::new();
                for tok in parts {
                    let v_part = tok.split('/').next().unwrap_or("");
                    let raw_idx: isize = v_part.parse().map_err(|_| {
                        Failure::malformed(format!(
                            "OBJ line {}: invalid face index `{tok}`",
                            line_no + 1
                        ))
                    })?;
                    let resolved = if raw_idx > 0 {
                        (raw_idx as usize).checked_sub(1)
                    } else if raw_idx < 0 {
                        verts.len().checked_sub(raw_idx.unsigned_abs())
                    } else {
                        None
                    };
                    let Some(idx) = resolved.filter(|&i| i < verts.len()) else {
                        return Err(Failure::malformed(format!(
                            "OBJ line {}: face vertex index `{raw_idx}` out of bounds",
                            line_no + 1
                        )));
                    };
                    indices.push(idx);
                }
                if indices.len() >= 3 {
                    faces.push(indices);
                }
            }
            _ => {}
        }
    }

    if verts.len() < 3 || faces.is_empty() {
        return Err(Failure::malformed(
            "OBJ massing requires at least 3 vertices (`v`) and 1 polygon face (`f`)",
        ));
    }

    let min_z = verts.iter().map(|v| v[2]).fold(f64::INFINITY, f64::min);
    let max_z = verts.iter().map(|v| v[2]).fold(f64::NEG_INFINITY, f64::max);
    let base_height = min_z.max(0.0);
    let ridge_height = (max_z - min_z) + base_height;
    if ridge_height - base_height < 0.5 {
        return Err(Failure::malformed(
            "OBJ massing vertical height span must be at least 0.5 m",
        ));
    }

    let hull = convex_hull_2d(verts.iter().map(|v| Vec2 { e: v[0], n: v[1] }).collect());
    if hull.len() < 3 || signed_area(&hull).abs() < 0.25 {
        return Err(Failure::malformed(
            "OBJ massing horizontal footprint area must be at least 0.25 m²",
        ));
    }

    let anchor_ll = LonLatDeg {
        lon: anchor.lon,
        lat: anchor.lat,
    };
    let mut footprint_ring: Vec<Position> = hull
        .iter()
        .map(|p| {
            let ll = enu_to_lon_lat(anchor_ll, *p);
            vec![ll.lon, ll.lat]
        })
        .collect();
    footprint_ring.push(footprint_ring[0].clone());

    let mut faces_3d = Vec::with_capacity(faces.len());
    for f in &faces {
        let mut ring_3d = Vec::with_capacity(f.len() + 1);
        for &idx in f {
            let [e, n, z] = verts[idx];
            let ll = enu_to_lon_lat(anchor_ll, Vec2 { e, n });
            let rel_z = (z - min_z).max(0.0);
            ring_3d.push(vec![ll.lon, ll.lat, rel_z]);
        }
        ring_3d.push(ring_3d[0].clone());
        faces_3d.push(vec![ring_3d]);
    }

    let mut next = match base {
        Some(prev) => prev.clone(),
        None => empty_scene_at(anchor),
    };
    let id = custom_id
        .map(str::to_string)
        .unwrap_or_else(|| format!("sandbox:obj-{}", next.scene.buildings.len() + 1));
    let src_ref = DataSourceRef::new(SANDBOX_PROVIDER_ID, Some(id.clone()));
    // Eaves prism uses 0.5 m base collar while `faces_3d` carries the exact 3D OBJ shell triangles.
    let eaves_height = base_height + (ridge_height - base_height).min(0.5);

    let building = BuildingObstacle {
        id: id.clone(),
        footprint: Footprint::Polygon(vec![footprint_ring]),
        base_height,
        roof_height: eaves_height,
        height_quality: HeightQuality::Explicit,
        source: Source {
            provider: SANDBOX_PROVIDER_ID.to_string(),
            source_id: id.clone(),
        },
        quality: Some(BuildingQuality {
            footprint: data_quality(
                DataQualityLevel::Explicit,
                src_ref.clone(),
                vec![],
                vec!["Wavefront OBJ 3D massing convex footprint".to_string()],
            ),
            height: data_quality(
                DataQualityLevel::Explicit,
                src_ref.clone(),
                vec![],
                vec!["Wavefront OBJ 3D massing vertex Z span".to_string()],
            ),
            roof: Some(data_quality(
                DataQualityLevel::Explicit,
                src_ref.clone(),
                vec![],
                vec!["Wavefront OBJ 3D mesh faces".to_string()],
            )),
        }),
        height_method: Some(HeightMethod::ExplicitTag),
        roof: Some(RoofResult {
            shape: RoofShape::Other,
            ridge_height: Some(ridge_height),
            quality: data_quality(
                DataQualityLevel::Explicit,
                src_ref,
                vec![],
                vec!["Wavefront OBJ 3D mesh faces".to_string()],
            ),
            faces_3d,
        }),
        conflicts: None,
        merged_from: None,
    };

    next.scene.buildings.retain(|b| b.id != id);
    next.scene.buildings.push(building);
    refresh_sandbox_metadata(&mut next, format!("imported OBJ 3D massing {id}"));
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensun_shadow_cpu::{Observer, SunAngles, When, point_sun_visibility};
    use std::f64::consts::FRAC_PI_4;

    #[test]
    fn sandbox_building_tree_height_override_and_obj_massing_cast_exact_shadows() {
        let origin = SceneOrigin {
            lon: 11.5756,
            lat: 48.1372,
        };
        let s1 = add_sandbox_building(
            None,
            &SandboxBuildingSpec {
                id: Some("prop-house".to_string()),
                lon: origin.lon,
                lat: origin.lat,
                width_metres: 12.0,
                depth_metres: 10.0,
                azimuth_deg: 0.0,
                eaves_height_metres: 6.0,
                ridge_height_metres: Some(9.0),
            },
            origin,
        )
        .unwrap();
        assert_eq!(s1.building_count, 1);

        let s2 = override_building_height(&s1, "prop-house", 14.0).unwrap();
        assert_eq!(s2.scene.buildings[0].roof_height, 14.0);

        let s3 = add_sandbox_tree(
            Some(&s2),
            &SandboxTreeSpec {
                id: Some("prop-oak".to_string()),
                lon: origin.lon + 0.0002,
                lat: origin.lat,
                height_metres: 11.0,
                crown_diameter_metres: 7.0,
                deciduous: true,
            },
            origin,
        )
        .unwrap();
        assert_eq!(s3.vegetation_count, 1);

        let s4 = remove_scene_obstacle(&s3, "prop-house").unwrap();
        assert_eq!(s4.building_count, 0);

        // Import a 10 m tall 3D pyramid Wavefront OBJ due south of observer `(0, 8)`
        let pyramid_obj = "\
            # 10m pyramid centered at (0, 0)\n\
            v -4.0 -4.0 0.0\n\
            v  4.0 -4.0 0.0\n\
            v  4.0  4.0 0.0\n\
            v -4.0  4.0 0.0\n\
            v  0.0  0.0 10.0\n\
            f 1 2 5\n\
            f 2 3 5\n\
            f 3 4 5\n\
            f 4 1 5\n";
        let s5 = import_obj_massing(Some(&s4), pyramid_obj, origin, Some("obj-pyramid")).unwrap();
        let north_obs = enu_to_lon_lat(
            LonLatDeg {
                lon: origin.lon,
                lat: origin.lat,
            },
            Vec2 { e: 0.0, n: 6.0 },
        );
        let vis = point_sun_visibility(
            &s5.scene,
            &Observer::ground(north_obs.lon, north_obs.lat, 1.0),
            When::Angles(SunAngles {
                altitude_rad: FRAC_PI_4,
                azimuth_rad: PI,
            }),
            None,
        )
        .unwrap();
        assert!(
            !vis.sunny,
            "10 m OBJ pyramid must shade observer 6 m north at 45° south sun"
        );
    }
}
