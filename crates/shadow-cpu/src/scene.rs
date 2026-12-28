//! Scene reduction to ENU geometry prisms, shared vertical datum resolution, and deciduous phenology.

use opensun_data_model::{
    Failure, Footprint, Geometry, OpenSunResult, PhenologyWindow, Position, Scene, TerrainModel,
};
use opensun_geometry::{
    LonLatDeg, PolygonWithHoles, Prism, Ring, RoofMesh, Vec3, build_roof_mesh, lon_lat_to_enu,
};
use opensun_solar::{SurfaceOrientation, surface_normal_enu};
use opensun_terrain::{ElevationGrid, sample_elevation};
use serde::{Deserialize, Serialize};

/// Bare-crown winter direct-beam transmissivity for leafless deciduous canopies
/// (Konarska et al. 2014, *Agricultural and Forest Meteorology* 184, 247-257).
pub const LEAF_OFF_TRANSMISSION: f64 = 0.55;

/// DEM grid plus optional horizon-march sampling parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerrainInput {
    pub grid: ElevationGrid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_metres: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_distance_metres: Option<f64>,
}

impl TerrainInput {
    pub fn new(grid: ElevationGrid) -> Self {
        Self {
            grid,
            step_metres: None,
            max_distance_metres: None,
        }
    }
}

/// Observer point, optional receiving surface orientation, and optional atmospheric turbidity.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Observer {
    pub lon: f64,
    pub lat: f64,
    pub height_above_ground: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfaceOrientation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linke_turbidity: Option<f64>,
}

impl Observer {
    /// Horizontal ground/eye observer with default clear-sky turbidity.
    pub fn ground(lon: f64, lat: f64, height_above_ground: f64) -> Self {
        Self {
            lon,
            lat,
            height_above_ground,
            surface: None,
            linke_turbidity: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ObstacleClass {
    Building,
    Vegetation,
}

/// One scene obstacle reduced to vertical prisms in the scene ENU frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedObstacle {
    pub id: String,
    pub obstacle_class: ObstacleClass,
    pub prisms: Vec<Prism>,
    pub transmission: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phenology: Option<PhenologyWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_mesh: Option<(RoofMesh, f64)>,
}

/// Deterministically ordered scene prisms ready for ray casting or planar projection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedScene {
    pub buildings: Vec<PreparedObstacle>,
    pub vegetation: Vec<PreparedObstacle>,
    pub limitations: Vec<Failure>,
    pub has_terrain: bool,
}

pub(crate) fn validate_lon_lat(lon: f64, lat: f64, prefix: &str) -> OpenSunResult<()> {
    if !lon.is_finite() || !(-180.0..=180.0).contains(&lon) {
        return Err(Failure::malformed(format!(
            "{prefix}.lon must be finite in [-180, 180] degrees, got {lon}"
        )));
    }
    if !lat.is_finite() || !(-90.0..=90.0).contains(&lat) {
        return Err(Failure::malformed(format!(
            "{prefix}.lat must be finite in [-90, 90] degrees, got {lat}"
        )));
    }
    Ok(())
}

pub(crate) fn validate_observer(observer: &Observer) -> OpenSunResult<()> {
    validate_lon_lat(observer.lon, observer.lat, "observer")?;
    if !observer.height_above_ground.is_finite() {
        return Err(Failure::malformed(format!(
            "observer.height_above_ground must be finite metres, got {}",
            observer.height_above_ground
        )));
    }
    if let Some(surface) = observer.surface {
        surface_normal_enu(surface).map_err(Failure::malformed)?;
    }
    if let Some(tl) = observer.linke_turbidity
        && (!tl.is_finite() || tl < 1.0)
    {
        return Err(Failure::malformed(format!(
            "observer.linke_turbidity must be finite and >= 1, got {tl}"
        )));
    }
    Ok(())
}

/// Ground elevation in metres at `(lon, lat)`; `0.0` (shared datum) when no DEM is supplied.
pub fn ground_elevation(terrain: Option<&TerrainInput>, lon: f64, lat: f64) -> OpenSunResult<f64> {
    match terrain {
        None => Ok(0.0),
        Some(t) => sample_elevation(&t.grid, lon, lat),
    }
}

fn to_ring(origin: LonLatDeg, positions: &[Position]) -> OpenSunResult<Ring> {
    let n = positions.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    for p in positions {
        if p.len() < 2 || !p[0].is_finite() || !p[1].is_finite() {
            return Err(Failure::malformed("polygon ring contains invalid position"));
        }
    }
    let closed = n >= 2
        && positions[n - 1][0] == positions[0][0]
        && positions[n - 1][1] == positions[0][1];
    let count = if closed { n - 1 } else { n };
    let mut out = Vec::with_capacity(count);
    for p in &positions[..count] {
        out.push(lon_lat_to_enu(
            origin,
            LonLatDeg {
                lon: p[0],
                lat: p[1],
            },
        ));
    }
    Ok(out)
}

fn polygon_rings_to_prism(
    origin: LonLatDeg,
    terrain: Option<&TerrainInput>,
    rings: &[Vec<Position>],
    base_height: f64,
    top_height: f64,
) -> OpenSunResult<Prism> {
    let Some(outer_positions) = rings.first() else {
        return Err(Failure::malformed("polygon without a valid outer ring"));
    };
    if outer_positions.len() < 4 {
        return Err(Failure::malformed("polygon without a valid outer ring"));
    }
    let anchor = &outer_positions[0];
    if anchor.len() < 2 || !anchor[0].is_finite() || !anchor[1].is_finite() {
        return Err(Failure::malformed("polygon outer ring anchor is invalid"));
    }
    let ground = ground_elevation(terrain, anchor[0], anchor[1])?;
    let outer = to_ring(origin, outer_positions)?;
    let mut holes = Vec::with_capacity(rings.len().saturating_sub(1));
    for hole_ring in &rings[1..] {
        holes.push(to_ring(origin, hole_ring)?);
    }
    Ok(Prism {
        footprint: PolygonWithHoles { outer, holes },
        base_height: ground + base_height,
        roof_height: ground + top_height,
    })
}

fn footprint_to_prisms(
    origin: LonLatDeg,
    terrain: Option<&TerrainInput>,
    footprint: &Footprint,
    base_height: f64,
    top_height: f64,
) -> OpenSunResult<Vec<Prism>> {
    match footprint {
        Footprint::Polygon(rings) => Ok(vec![polygon_rings_to_prism(
            origin,
            terrain,
            rings,
            base_height,
            top_height,
        )?]),
        Footprint::MultiPolygon(polys) => {
            let mut prisms = Vec::with_capacity(polys.len());
            for rings in polys {
                prisms.push(polygon_rings_to_prism(
                    origin,
                    terrain,
                    rings,
                    base_height,
                    top_height,
                )?);
            }
            Ok(prisms)
        }
    }
}

fn first_footprint_anchor(footprint: &Footprint) -> Option<&Position> {
    let outer = match footprint {
        Footprint::Polygon(rings) => rings.first(),
        Footprint::MultiPolygon(polys) => polys.first().and_then(|rings| rings.first()),
    }?;
    outer.first()
}

fn prepare_building_roof_mesh(
    origin: LonLatDeg,
    terrain: Option<&TerrainInput>,
    b: &opensun_data_model::BuildingObstacle,
    limitations: &mut Vec<Failure>,
) -> OpenSunResult<Option<(RoofMesh, f64)>> {
    let Some(roof) = &b.roof else {
        return Ok(None);
    };
    if roof.faces_3d.is_empty() {
        return Ok(None);
    }
    let ground = match first_footprint_anchor(&b.footprint) {
        Some(anchor) => {
            if anchor.len() < 2 || !anchor[0].is_finite() || !anchor[1].is_finite() {
                return Err(Failure::malformed("polygon outer ring anchor is invalid"));
            }
            ground_elevation(terrain, anchor[0], anchor[1])?
        }
        None => ground_elevation(terrain, origin.lon, origin.lat)?,
    };
    let default_rel_z = b.roof_height - b.base_height;
    let z_of = |pos: &Position| pos.get(2).copied().unwrap_or(default_rel_z);

    let mut has_interior_hole = false;
    let mut polys_3d = Vec::with_capacity(roof.faces_3d.len());
    for face in &roof.faces_3d {
        if face.len() > 1 {
            has_interior_hole = true;
        }
        for ring in face {
            for pos in ring {
                if pos.len() < 2
                    || !pos[0].is_finite()
                    || !pos[1].is_finite()
                    || pos.get(2).is_some_and(|z| !z.is_finite())
                {
                    return Err(Failure::malformed(
                        "3D roof face ring contains invalid position",
                    ));
                }
            }
        }
        let Some(outer) = face.first() else {
            continue;
        };
        if outer.is_empty() {
            continue;
        }
        let n = outer.len();
        let closed = n >= 2
            && outer[n - 1][0] == outer[0][0]
            && outer[n - 1][1] == outer[0][1]
            && z_of(&outer[n - 1]) == z_of(&outer[0]);
        let count = if closed { n - 1 } else { n };
        if count < 3 {
            continue;
        }
        let mut ring_3d = Vec::with_capacity(count);
        for pos in &outer[..count] {
            let enu = lon_lat_to_enu(
                origin,
                LonLatDeg {
                    lon: pos[0],
                    lat: pos[1],
                },
            );
            ring_3d.push(Vec3 {
                e: enu.e,
                n: enu.n,
                u: ground + b.base_height + z_of(pos),
            });
        }
        polys_3d.push(ring_3d);
    }

    let mesh = build_roof_mesh(&polys_3d);
    if mesh.triangles.is_empty() {
        Ok(None)
    } else {
        if has_interior_hole {
            limitations.push(Failure::limitation(format!(
                "building {}: 3D roof face contains interior hole ring(s); triangulated outer boundary only (interior roof openings treated as opaque)",
                b.id
            )));
        }
        Ok(Some((mesh, ground + b.roof_height)))
    }
}

/// Reduce a [`Scene`] to ENU prisms once for single-point or temporal queries.
pub fn prepare_scene(scene: &Scene, terrain: Option<&TerrainInput>) -> OpenSunResult<PreparedScene> {
    validate_lon_lat(scene.origin.lon, scene.origin.lat, "scene.origin")?;
    let origin = LonLatDeg {
        lon: scene.origin.lon,
        lat: scene.origin.lat,
    };

    let mut limitations = Vec::new();
    if terrain.is_none() {
        limitations.push(Failure::limitation(
            "no DEM supplied: the terrain horizon was not evaluated and all heights are taken relative to a single shared ground datum",
        ));
    } else if let Some(terrain_ref) = &scene.terrain {
        if let Some(quality) = &terrain_ref.quality {
            for assumption in &quality.assumptions {
                limitations.push(Failure::limitation(assumption.clone()));
            }
        } else if terrain_ref.model != TerrainModel::Dtm {
            limitations.push(Failure::limitation(format!(
                "terrain surface model is {}: elevations may already include buildings and canopy, so an answer derived from it can double-count obstacles modelled separately",
                terrain_ref.model.as_str()
            )));
        }
    }

    let mut buildings = Vec::with_capacity(scene.buildings.len());
    for b in &scene.buildings {
        let prisms = footprint_to_prisms(origin, terrain, &b.footprint, b.base_height, b.roof_height)?;
        let roof_mesh = prepare_building_roof_mesh(origin, terrain, b, &mut limitations)?;
        buildings.push(PreparedObstacle {
            id: b.id.clone(),
            obstacle_class: ObstacleClass::Building,
            prisms,
            transmission: 0.0,
            phenology: None,
            roof_mesh,
        });
    }

    let mut vegetation = Vec::with_capacity(scene.vegetation.len());
    for v in &scene.vegetation {
        let prisms = match &v.geometry {
            Geometry::Point(_) | Geometry::LineString(_) => {
                limitations.push(Failure::limitation(format!(
                    "vegetation {}: {} geometry has no volume and was not modelled as an occluder",
                    v.id,
                    v.geometry.geometry_type_name()
                )));
                continue;
            }
            Geometry::Polygon(rings) => {
                if v.transmission.direct >= 1.0 {
                    continue;
                }
                vec![polygon_rings_to_prism(
                    origin,
                    terrain,
                    rings,
                    v.base_height,
                    v.top_height,
                )?]
            }
            Geometry::MultiPolygon(polys) => {
                if v.transmission.direct >= 1.0 {
                    continue;
                }
                let mut prisms = Vec::with_capacity(polys.len());
                for rings in polys {
                    prisms.push(polygon_rings_to_prism(
                        origin,
                        terrain,
                        rings,
                        v.base_height,
                        v.top_height,
                    )?);
                }
                prisms
            }
        };
        vegetation.push(PreparedObstacle {
            id: v.id.clone(),
            obstacle_class: ObstacleClass::Vegetation,
            prisms,
            transmission: v.transmission.direct,
            phenology: v.phenology,
            roof_mesh: None,
        });
    }

    buildings.sort_by(|a, b| a.id.cmp(&b.id));
    vegetation.sort_by(|a, b| a.id.cmp(&b.id));
    limitations.sort_by(|a, b| a.detail().cmp(b.detail()));

    Ok(PreparedScene {
        buildings,
        vegetation,
        limitations,
        has_terrain: terrain.is_some(),
    })
}

pub(crate) use opensun_solar::{civil_from_days, days_from_civil, days_in_month};

/// Deterministic UTC day-of-year (`1..=366`) from UTC epoch milliseconds.
pub fn utc_day_of_year(timestamp_ms: f64) -> u16 {
    if !timestamp_ms.is_finite() {
        return 1;
    }
    let days_f = (timestamp_ms / 86_400_000.0).floor();
    // Clamp well inside i64 civil calendar bounds (-1_000_000..=1_000_000 years) to avoid overflow.
    if !(-400_000_000.0..=400_000_000.0).contains(&days_f) {
        return 1;
    }
    let days = days_f as i64;
    let (year, _, _) = civil_from_days(days);
    let jan1 = days_from_civil(year, 1, 1);
    (days - jan1 + 1) as u16
}

/// Evaluate whether `day_of_year` (`1..=366`) falls inside the half-open leaf-on window
/// `[leaf_on_start, leaf_on_end)`, including Southern-Hemisphere year-wrap windows.
pub fn is_leaf_on_day(phenology: PhenologyWindow, day_of_year: u16) -> bool {
    if phenology.leaf_on_start == phenology.leaf_on_end {
        false
    } else if phenology.leaf_on_start < phenology.leaf_on_end {
        day_of_year >= phenology.leaf_on_start && day_of_year < phenology.leaf_on_end
    } else {
        day_of_year >= phenology.leaf_on_start || day_of_year < phenology.leaf_on_end
    }
}

/// Resolve an obstacle's direct-beam transmission at an optional UTC timestamp, applying
/// deciduous phenology when present and returning any associated data-limitation note.
pub fn resolve_obstacle_transmission(
    obstacle: &PreparedObstacle,
    timestamp_ms: Option<f64>,
) -> (f64, Option<Failure>) {
    let Some(p) = obstacle.phenology else {
        return (obstacle.transmission, None);
    };
    let Some(ts) = timestamp_ms else {
        return (
            obstacle.transmission,
            Some(Failure::limitation(format!(
                "vegetation {}: sun angles carry no calendar date, so phenology [{}, {}) could not be evaluated and leaf-on transmission {} was used",
                obstacle.id, p.leaf_on_start, p.leaf_on_end, obstacle.transmission
            ))),
        );
    };
    if is_leaf_on_day(p, utc_day_of_year(ts)) {
        (obstacle.transmission, None)
    } else {
        let eff = obstacle.transmission.max(LEAF_OFF_TRANSMISSION);
        (
            eff,
            Some(Failure::limitation(format!(
                "vegetation {}: evaluated outside leaf-on window [{}, {}); assumed bare-crown transmission {} (Konarska et al. 2014)",
                obstacle.id, p.leaf_on_start, p.leaf_on_end, eff
            ))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensun_data_model::{SceneOrigin, Source, Transmission, VegetationObstacle};

    #[test]
    fn utc_day_of_year_handles_leap_and_common_years() {
        // 2024-01-01T00:00:00Z
        assert_eq!(
            utc_day_of_year((days_from_civil(2024, 1, 1) as f64) * 86_400_000.0),
            1
        );
        // 2024-02-29T12:00:00Z (leap day = day 60)
        assert_eq!(
            utc_day_of_year((days_from_civil(2024, 2, 29) as f64) * 86_400_000.0 + 43_200_000.0),
            60
        );
        // 2024-12-31T23:59:59Z (leap year end = day 366)
        assert_eq!(
            utc_day_of_year((days_from_civil(2024, 12, 31) as f64) * 86_400_000.0 + 86_399_000.0),
            366
        );
        // 2023-03-01T00:00:00Z (common year = day 60)
        assert_eq!(
            utc_day_of_year((days_from_civil(2023, 3, 1) as f64) * 86_400_000.0),
            60
        );
        // 2023-12-31T23:59:59Z (common year end = day 365)
        assert_eq!(
            utc_day_of_year((days_from_civil(2023, 12, 31) as f64) * 86_400_000.0 + 86_399_000.0),
            365
        );
    }

    #[test]
    fn leaf_on_window_half_open_and_year_wrap() {
        let nh = PhenologyWindow {
            leaf_on_start: 105,
            leaf_on_end: 290,
        };
        assert!(!is_leaf_on_day(nh, 104));
        assert!(is_leaf_on_day(nh, 105));
        assert!(is_leaf_on_day(nh, 200));
        assert!(!is_leaf_on_day(nh, 290));

        let sh = PhenologyWindow {
            leaf_on_start: 274,
            leaf_on_end: 121,
        };
        assert!(is_leaf_on_day(sh, 274));
        assert!(is_leaf_on_day(sh, 365));
        assert!(is_leaf_on_day(sh, 1));
        assert!(is_leaf_on_day(sh, 120));
        assert!(!is_leaf_on_day(sh, 121));
        assert!(!is_leaf_on_day(sh, 180));

        let empty = PhenologyWindow {
            leaf_on_start: 150,
            leaf_on_end: 150,
        };
        assert!(!is_leaf_on_day(empty, 150));
        assert!(!is_leaf_on_day(empty, 1));
    }

    #[test]
    fn non_areal_vegetation_reported_and_skipped() {
        let scene = Scene {
            origin: SceneOrigin { lon: 0.0, lat: 0.0 },
            buildings: vec![],
            vegetation: vec![
                VegetationObstacle {
                    id: "pt-tree".to_string(),
                    geometry: Geometry::Point(vec![0.0, 0.0]),
                    base_height: 0.0,
                    top_height: 8.0,
                    transmission: Transmission { direct: 0.3 },
                    phenology: None,
                    source: Source {
                        provider: "test".to_string(),
                        source_id: "1".to_string(),
                    },
                    kind: None,
                    crown_diameter_metres: None,
                    leaf_type: None,
                    quality: None,
                },
                VegetationObstacle {
                    id: "row".to_string(),
                    geometry: Geometry::LineString(vec![vec![0.0, 0.0], vec![0.001, 0.0]]),
                    base_height: 0.0,
                    top_height: 6.0,
                    transmission: Transmission { direct: 0.4 },
                    phenology: None,
                    source: Source {
                        provider: "test".to_string(),
                        source_id: "2".to_string(),
                    },
                    kind: None,
                    crown_diameter_metres: None,
                    leaf_type: None,
                    quality: None,
                },
            ],
            terrain: None,
        };
        let prepared = prepare_scene(&scene, None).expect("prepare succeeded");
        assert!(prepared.vegetation.is_empty());
        assert!(prepared.limitations.iter().any(|f| {
            f.detail()
                == "vegetation pt-tree: Point geometry has no volume and was not modelled as an occluder"
        }));
        assert!(prepared.limitations.iter().any(|f| {
            f.detail()
                == "vegetation row: LineString geometry has no volume and was not modelled as an occluder"
        }));
    }

    #[test]
    fn roof_face_interior_hole_ring_records_data_limitation_and_validates_coords() {
        use opensun_data_model::{
            BuildingObstacle, DataQualityLevel, DataSourceRef, HeightQuality, RoofResult,
            RoofShape, data_quality,
        };

        let origin = SceneOrigin { lon: 11.58, lat: 48.14 };
        let src = DataSourceRef {
            provider: "cityjson".to_string(),
            source_id: Some("b-hole".to_string()),
            dataset: None,
            version: None,
        };
        let outer = vec![
            vec![11.5800, 48.1400, 6.0],
            vec![11.5802, 48.1400, 6.0],
            vec![11.5802, 48.1401, 10.0],
            vec![11.5800, 48.1401, 10.0],
            vec![11.5800, 48.1400, 6.0],
        ];
        let hole = vec![
            vec![11.58005, 48.14002, 7.0],
            vec![11.58015, 48.14002, 7.0],
            vec![11.58015, 48.14008, 9.0],
            vec![11.58005, 48.14002, 7.0],
        ];
        let scene = Scene {
            origin,
            buildings: vec![BuildingObstacle {
                id: "b-hole".to_string(),
                footprint: Footprint::Polygon(vec![vec![
                    vec![11.5800, 48.1400],
                    vec![11.5802, 48.1400],
                    vec![11.5802, 48.1401],
                    vec![11.5800, 48.1401],
                    vec![11.5800, 48.1400],
                ]]),
                base_height: 0.0,
                roof_height: 6.0,
                height_quality: HeightQuality::Surveyed,
                source: Source {
                    provider: "cityjson".to_string(),
                    source_id: "b-hole".to_string(),
                },
                quality: None,
                height_method: None,
                roof: Some(RoofResult {
                    shape: RoofShape::Gabled,
                    ridge_height: Some(10.0),
                    quality: data_quality(DataQualityLevel::Authoritative, src, vec![], vec![]),
                    faces_3d: vec![vec![outer, hole]],
                }),
                conflicts: None,
                merged_from: None,
            }],
            vegetation: vec![],
            terrain: None,
        };

        let prepared = prepare_scene(&scene, None).expect("prepare succeeded");
        assert!(prepared.buildings[0].roof_mesh.is_some());
        assert!(prepared.limitations.iter().any(|f| {
            f.detail().contains("building b-hole: 3D roof face contains interior hole ring(s)")
        }));
    }
}