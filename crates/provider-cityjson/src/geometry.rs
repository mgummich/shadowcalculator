//! CityJSON geometry primitives: quantised vertex dereferencing, surface extraction
//! from `Solid`/`MultiSurface` boundaries + semantics, ring closure and validation.

use opensun_data_model::{Failure, OpenSunResult, Position};
use serde_json::Value;
use std::collections::BTreeSet;

/// Dereferenced vertex `[lon, lat, z_metres]` after `vertices[i] * scale + translate`.
/// `z` is an absolute elevation, not ground-relative.
pub type RealVertex = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub scale: [f64; 3],
    pub translate: [f64; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            scale: [1.0, 1.0, 1.0],
            translate: [0.0, 0.0, 0.0],
        }
    }
}

fn num3(v: &Value) -> Option<[f64; 3]> {
    let arr = v.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    let a = arr[0].as_f64()?;
    let b = arr[1].as_f64()?;
    let c = arr[2].as_f64()?;
    Some([a, b, c])
}

/// Read `transform.scale` and `transform.translate`, defaulting to identity when absent or null,
/// and failing cleanly on malformed `transform` objects or non-positive/non-finite scale factors.
pub fn read_transform(raw: Option<&Value>) -> OpenSunResult<Transform> {
    let Some(val) = raw.filter(|v| !v.is_null()) else {
        return Ok(Transform::default());
    };
    let Some(obj) = val.as_object() else {
        return Err(Failure::malformed("transform must be an object"));
    };
    let scale = match obj.get("scale").filter(|v| !v.is_null()) {
        None => [1.0, 1.0, 1.0],
        Some(sv) => {
            let Some(s) = num3(sv) else {
                return Err(Failure::malformed(
                    "transform.scale must be a 3-number array",
                ));
            };
            if s.iter().any(|x| !x.is_finite() || *x <= 0.0) {
                return Err(Failure::malformed(
                    "transform.scale entries must be finite and > 0",
                ));
            }
            s
        }
    };
    let translate = match obj.get("translate").filter(|v| !v.is_null()) {
        None => [0.0, 0.0, 0.0],
        Some(tv) => {
            let Some(t) = num3(tv) else {
                return Err(Failure::malformed(
                    "transform.translate must be a 3-number array",
                ));
            };
            if t.iter().any(|x| !x.is_finite()) {
                return Err(Failure::malformed(
                    "transform.translate entries must be finite",
                ));
            }
            t
        }
    };
    Ok(Transform { scale, translate })
}

/// Dereference `document.vertices` into real coordinates (`v * scale + translate`).
pub fn resolve_vertices(raw: &Value, transform: &Transform) -> OpenSunResult<Vec<RealVertex>> {
    let Some(arr) = raw.as_array() else {
        return Err(Failure::malformed("vertices is not an array"));
    };
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let Some([vx, vy, vz]) = num3(item) else {
            return Err(Failure::malformed(format!(
                "vertices[{i}] is not a 3-number array"
            )));
        };
        let x = vx * transform.scale[0] + transform.translate[0];
        let y = vy * transform.scale[1] + transform.translate[1];
        let z = vz * transform.scale[2] + transform.translate[2];
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Err(Failure::malformed(format!(
                "vertices[{i}] produced a non-finite coordinate"
            )));
        }
        out.push([x, y, z]);
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceGeometryType {
    Solid,
    MultiSurface,
}

impl SurfaceGeometryType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::MultiSurface => "MultiSurface",
        }
    }
}

/// One boundary surface: outer ring first, then holes, as unclosed raw vertex indices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSurface {
    pub rings: Vec<Vec<i64>>,
    pub semantic_type: Option<String>,
}

/// Flatten a `Solid`'s shells or a `MultiSurface`'s surfaces into a list of `RawSurface`s
/// paired with optional CityJSON semantic surface types.
pub fn extract_surfaces(
    geom_type: SurfaceGeometryType,
    boundaries: Option<&Value>,
    semantics: Option<&Value>,
) -> OpenSunResult<Vec<RawSurface>> {
    let sem_obj = semantics.and_then(Value::as_object);
    let sem_surfaces = sem_obj
        .and_then(|s| s.get("surfaces"))
        .and_then(Value::as_array);
    let sem_values = sem_obj
        .and_then(|s| s.get("values"))
        .and_then(Value::as_array);

    let sem_type_at = |idx_val: Option<&Value>| -> Option<String> {
        let idx = usize::try_from(idx_val?.as_i64()?).ok()?;
        sem_surfaces?
            .get(idx)?
            .as_object()?
            .get("type")?
            .as_str()
            .map(str::to_string)
    };

    let surface_from =
        |surf: &Value, sem_idx: Option<&Value>, at: &str| -> OpenSunResult<RawSurface> {
            let Some(surf_arr) = surf.as_array() else {
                return Err(Failure::malformed(format!("{at}: surface has no rings")));
            };
            if surf_arr.is_empty() {
                return Err(Failure::malformed(format!("{at}: surface has no rings")));
            }
            let mut rings = Vec::with_capacity(surf_arr.len());
            for (i, ring_val) in surf_arr.iter().enumerate() {
                let Some(ring_arr) = ring_val.as_array() else {
                    return Err(Failure::malformed(format!(
                        "{at}[{i}]: ring is not an array of vertex indices"
                    )));
                };
                let mut ring = Vec::with_capacity(ring_arr.len());
                for n in ring_arr {
                    let Some(idx) = n.as_i64() else {
                        return Err(Failure::malformed(format!(
                            "{at}[{i}]: ring is not an array of vertex indices"
                        )));
                    };
                    ring.push(idx);
                }
                rings.push(ring);
            }
            Ok(RawSurface {
                rings,
                semantic_type: sem_type_at(sem_idx),
            })
        };

    match geom_type {
        SurfaceGeometryType::MultiSurface => {
            let Some(b_arr) = boundaries.and_then(Value::as_array) else {
                return Err(Failure::malformed(
                    "MultiSurface.boundaries is not an array",
                ));
            };
            let mut out = Vec::with_capacity(b_arr.len());
            for (i, surf) in b_arr.iter().enumerate() {
                let sem_idx = sem_values.and_then(|vals| vals.get(i));
                out.push(surface_from(surf, sem_idx, &format!("boundaries[{i}]"))?);
            }
            Ok(out)
        }
        SurfaceGeometryType::Solid => {
            let Some(b_arr) = boundaries.and_then(Value::as_array) else {
                return Err(Failure::malformed("Solid.boundaries is not an array"));
            };
            let mut out = Vec::new();
            for (shell_idx, shell_val) in b_arr.iter().enumerate() {
                let Some(shell) = shell_val.as_array() else {
                    return Err(Failure::malformed(format!(
                        "boundaries[{shell_idx}]: shell is not an array"
                    )));
                };
                let shell_sem = sem_values
                    .and_then(|vals| vals.get(shell_idx))
                    .and_then(Value::as_array);
                for (i, surf) in shell.iter().enumerate() {
                    let sem_idx = shell_sem.and_then(|vals| vals.get(i));
                    out.push(surface_from(
                        surf,
                        sem_idx,
                        &format!("boundaries[{shell_idx}][{i}]"),
                    )?);
                }
            }
            Ok(out)
        }
    }
}

fn canonical_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

/// Convert a CityJSON unclosed vertex-index ring into a closed, validated `[lon, lat]` ring.
pub fn ring_positions(
    indices: &[i64],
    vertices: &[RealVertex],
    at: &str,
) -> OpenSunResult<Vec<Position>> {
    if indices.len() < 3 {
        return Err(Failure::malformed(format!(
            "{at}: ring has {} vertices, need >= 3",
            indices.len()
        )));
    }
    let mut positions = Vec::with_capacity(indices.len() + 1);
    let mut distinct = BTreeSet::new();
    for &idx in indices {
        if idx < 0 || (idx as usize) >= vertices.len() {
            let upper = vertices.len().saturating_sub(1);
            return Err(Failure::malformed(format!(
                "{at}: vertex index {idx} out of range (0..{upper})"
            )));
        }
        let [lon, lat, _z] = vertices[idx as usize];
        if !(-180.0..=180.0).contains(&lon) {
            return Err(Failure::malformed(format!(
                "{at}: vertex index {idx} has longitude {lon} out of range"
            )));
        }
        if !(-90.0..=90.0).contains(&lat) {
            return Err(Failure::malformed(format!(
                "{at}: vertex index {idx} has latitude {lat} out of range"
            )));
        }
        distinct.insert((canonical_bits(lon), canonical_bits(lat)));
        positions.push(vec![lon, lat]);
    }
    if distinct.len() < 3 {
        return Err(Failure::malformed(format!(
            "{at}: ring needs >= 3 distinct positions, got {}",
            distinct.len()
        )));
    }
    let first = positions[0].clone();
    positions.push(first);
    Ok(positions)
}

/// Convert a CityJSON unclosed vertex-index ring into a closed, validated 3D
/// `[lon, lat, (z - min_z).max(0.0)]` ring, checking 3D `(lon, lat, z)` distinctness so
/// steeply pitched or vertical roof elements sharing `(lon, lat)` at different `z` succeed.
pub fn ring_positions_3d(
    indices: &[i64],
    vertices: &[RealVertex],
    min_z: f64,
    at: &str,
) -> OpenSunResult<Vec<Position>> {
    if indices.len() < 3 {
        return Err(Failure::malformed(format!(
            "{at}: ring has {} vertices, need >= 3",
            indices.len()
        )));
    }
    let mut positions = Vec::with_capacity(indices.len() + 1);
    let mut distinct = BTreeSet::new();
    for &idx in indices {
        if idx < 0 || (idx as usize) >= vertices.len() {
            let upper = vertices.len().saturating_sub(1);
            return Err(Failure::malformed(format!(
                "{at}: vertex index {idx} out of range (0..{upper})"
            )));
        }
        let [lon, lat, z] = vertices[idx as usize];
        if !(-180.0..=180.0).contains(&lon) {
            return Err(Failure::malformed(format!(
                "{at}: vertex index {idx} has longitude {lon} out of range"
            )));
        }
        if !(-90.0..=90.0).contains(&lat) {
            return Err(Failure::malformed(format!(
                "{at}: vertex index {idx} has latitude {lat} out of range"
            )));
        }
        let z_rel = (z - min_z).max(0.0);
        distinct.insert((
            canonical_bits(lon),
            canonical_bits(lat),
            canonical_bits(z_rel),
        ));
        positions.push(vec![lon, lat, z_rel]);
    }
    if distinct.len() < 3 {
        return Err(Failure::malformed(format!(
            "{at}: ring needs >= 3 distinct 3D positions, got {}",
            distinct.len()
        )));
    }
    let first = positions[0].clone();
    positions.push(first);
    Ok(positions)
}

/// Planar shoelace area in degree-squared units for comparing candidate ground rings on one object.
pub fn ring_area(ring: &[Position]) -> f64 {
    if ring.len() < 2 {
        return 0.0;
    }
    let mut a = 0.0;
    for i in 0..ring.len() - 1 {
        let p = &ring[i];
        let q = &ring[i + 1];
        a += p[0] * q[1] - q[0] * p[1];
    }
    a.abs() * 0.5
}
