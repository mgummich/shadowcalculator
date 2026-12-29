//! Authoritative `f64` 3D roof-facet and vertical-facade solar potential engine.
//!
//! Evaluates direct-sun hours, hemispherical tilted-surface Sky View Factor (`SVF`), Hay-Davies
//! Global Tilted Irradiation (`GTI`), and NREL PVWatts v5 specific yield across triangulated
//! surveyed LoD2 3D roof faces, 2.5D flat roofs, and exterior building walls.

use crate::exposure::LimitationCollector;
use crate::scene::{
    Observer, PreparedObstacle, PreparedScene, TerrainInput, ground_elevation, prepare_scene,
};
use crate::svf::{SkyViewOptions, sky_view_with_prepared};
use crate::visibility::{SampleContext, When, resolve_sun_at_coords, visibility_sample_only};
use opensun_data_model::{Failure, OpenSunResult, Scene};
use opensun_geometry::{LonLatDeg, Triangle3, Vec2, Vec3, enu_to_lon_lat, signed_area};
use opensun_solar::{
    DEFAULT_ALBEDO, DEFAULT_LINKE_TURBIDITY, MAX_TEMPORAL_SAMPLES, MIN_TEMPORAL_INTERVAL_MINUTES,
    PvSpec, SurfaceOrientation, pv_yield_kwh_from_irradiation_wh,
};
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, PI};

/// Outward normal offset (`5 cm`) preventing self-intersection against a facet's own plane.
const FACET_SAMPLE_OFFSET_M: f64 = 0.05;
const MIN_FACADE_EDGE_M: f64 = 1.0;
const MIN_FACADE_HEIGHT_M: f64 = 0.5;
const MIN_ROOF_TRIANGLE_AREA_M2: f64 = 0.05;
/// Standard crystalline-silicon rooftop module power density (`200 Wp/m²` = `0.20 kWp/m²`).
const ROOF_PV_DENSITY_KWP_PER_M2: f64 = 0.20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurfaceFacetKind {
    Roof,
    Facade,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceSolarRequest {
    /// Optional target building ID; when `None`, evaluates all buildings in the scene.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub building_id: Option<String>,
    pub start: f64,
    pub end: f64,
    pub interval_minutes: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linke_turbidity: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceFacetSolar {
    pub building_id: String,
    pub facet_index: usize,
    pub kind: SurfaceFacetKind,
    pub area_m2: f64,
    pub tilt_deg: f64,
    pub azimuth_deg: f64,
    /// Closed 3D ring of `[lon, lat, height_above_scene_datum_m]` vertices for 3D rendering.
    pub polygon_3d: Vec<[f64; 3]>,
    pub svf_surface: f64,
    pub direct_sun_hours: f64,
    pub direct_irradiation_wh_per_m2: f64,
    pub global_irradiation_wh_per_m2: f64,
    pub specific_pv_yield_kwh_per_kwp: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildingSolarSummary {
    pub building_id: String,
    pub roof_area_m2: f64,
    pub facade_area_m2: f64,
    pub roof_mean_gti_wh_per_m2: f64,
    pub roof_best_gti_wh_per_m2: f64,
    pub facade_mean_gti_wh_per_m2: f64,
    pub estimated_pv_capacity_kwp: f64,
    pub estimated_pv_yield_kwh: f64,
    pub facets: Vec<SurfaceFacetSolar>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneSurfaceSolarResult {
    pub buildings: Vec<BuildingSolarSummary>,
    pub min_facet_gti_wh_per_m2: f64,
    pub max_facet_gti_wh_per_m2: f64,
    pub sample_count: usize,
    pub limitations: Vec<Failure>,
}

struct CandidateFacet {
    kind: SurfaceFacetKind,
    area_m2: f64,
    sample_origin: Vec3,
    orientation: SurfaceOrientation,
    polygon_3d: Vec<[f64; 3]>,
}

fn enu_vertex_to_wgs84_3d(origin_ll: LonLatDeg, v: Vec3) -> [f64; 3] {
    let ll = enu_to_lon_lat(origin_ll, Vec2 { e: v.e, n: v.n });
    [ll.lon, ll.lat, v.u]
}

fn roof_triangle_facet(origin_ll: LonLatDeg, tri: Triangle3) -> Option<CandidateFacet> {
    let ab = Vec3 {
        e: tri.b.e - tri.a.e,
        n: tri.b.n - tri.a.n,
        u: tri.b.u - tri.a.u,
    };
    let ac = Vec3 {
        e: tri.c.e - tri.a.e,
        n: tri.c.n - tri.a.n,
        u: tri.c.u - tri.a.u,
    };
    let mut cross = Vec3 {
        e: ab.n * ac.u - ab.u * ac.n,
        n: ab.u * ac.e - ab.e * ac.u,
        u: ab.e * ac.n - ab.n * ac.e,
    };
    let norm = (cross.e * cross.e + cross.n * cross.n + cross.u * cross.u).sqrt();
    let area_m2 = 0.5 * norm;
    if !area_m2.is_finite() || area_m2 < MIN_ROOF_TRIANGLE_AREA_M2 {
        return None;
    }

    let (v0, v1, v2) = if cross.u < 0.0 {
        cross.e = -cross.e;
        cross.n = -cross.n;
        cross.u = -cross.u;
        (tri.a, tri.c, tri.b)
    } else {
        (tri.a, tri.b, tri.c)
    };
    let unit = Vec3 {
        e: cross.e / norm,
        n: cross.n / norm,
        u: (cross.u / norm).clamp(0.0, 1.0),
    };
    let tilt_rad = unit.u.acos();
    let azimuth_rad = if tilt_rad < 1e-6 {
        PI
    } else {
        unit.e.atan2(unit.n).rem_euclid(2.0 * PI)
    };
    let centroid = Vec3 {
        e: (v0.e + v1.e + v2.e) / 3.0 + FACET_SAMPLE_OFFSET_M * unit.e,
        n: (v0.n + v1.n + v2.n) / 3.0 + FACET_SAMPLE_OFFSET_M * unit.n,
        u: (v0.u + v1.u + v2.u) / 3.0 + FACET_SAMPLE_OFFSET_M * unit.u,
    };
    let p0 = enu_vertex_to_wgs84_3d(origin_ll, v0);
    let p1 = enu_vertex_to_wgs84_3d(origin_ll, v1);
    let p2 = enu_vertex_to_wgs84_3d(origin_ll, v2);

    Some(CandidateFacet {
        kind: SurfaceFacetKind::Roof,
        area_m2,
        sample_origin: centroid,
        orientation: SurfaceOrientation {
            tilt_rad,
            azimuth_rad,
        },
        polygon_3d: vec![p0, p1, p2, p0],
    })
}

fn collect_building_facets(
    origin_ll: LonLatDeg,
    obstacle: &PreparedObstacle,
) -> Vec<CandidateFacet> {
    let mut facets = Vec::new();

    // 1. Roof facets: surveyed 3D triangles when available, else flat 2.5D prism roof tops.
    if let Some((mesh, _)) = &obstacle.roof_mesh
        && !mesh.triangles.is_empty()
    {
        for &tri in &mesh.triangles {
            if let Some(f) = roof_triangle_facet(origin_ll, tri) {
                facets.push(f);
            }
        }
    } else {
        for prism in &obstacle.prisms {
            let outer = &prism.footprint.outer;
            if outer.len() < 3 {
                continue;
            }
            let holes_area: f64 = prism
                .footprint
                .holes
                .iter()
                .map(|h| signed_area(h).abs())
                .sum();
            let area_m2 = (signed_area(outer).abs() - holes_area).max(0.0);
            if area_m2 < MIN_ROOF_TRIANGLE_AREA_M2 {
                continue;
            }
            let inv_n = 1.0 / (outer.len() as f64);
            let ce = outer.iter().map(|v| v.e).sum::<f64>() * inv_n;
            let cn = outer.iter().map(|v| v.n).sum::<f64>() * inv_n;
            let mut ring_3d: Vec<[f64; 3]> = outer
                .iter()
                .map(|v| {
                    enu_vertex_to_wgs84_3d(
                        origin_ll,
                        Vec3 {
                            e: v.e,
                            n: v.n,
                            u: prism.roof_height,
                        },
                    )
                })
                .collect();
            if let Some(&first) = ring_3d.first() {
                ring_3d.push(first);
            }
            facets.push(CandidateFacet {
                kind: SurfaceFacetKind::Roof,
                area_m2,
                sample_origin: Vec3 {
                    e: ce,
                    n: cn,
                    u: prism.roof_height + FACET_SAMPLE_OFFSET_M,
                },
                orientation: SurfaceOrientation {
                    tilt_rad: 0.0,
                    azimuth_rad: PI,
                },
                polygon_3d: ring_3d,
            });
        }
    }

    // 2. Exterior vertical wall quads across each building prism.
    for prism in &obstacle.prisms {
        let wall_h = prism.roof_height - prism.base_height;
        if wall_h < MIN_FACADE_HEIGHT_M || prism.footprint.outer.len() < 3 {
            continue;
        }
        let outer = &prism.footprint.outer;
        let ccw = signed_area(outer) >= 0.0;
        for i in 0..outer.len() {
            let a = outer[i];
            let b = outer[(i + 1) % outer.len()];
            let de = b.e - a.e;
            let dn = b.n - a.n;
            let edge_len = de.hypot(dn);
            if edge_len < MIN_FACADE_EDGE_M {
                continue;
            }
            let (ne, nn) = if ccw {
                (dn / edge_len, -de / edge_len)
            } else {
                (-dn / edge_len, de / edge_len)
            };
            let azimuth_rad = ne.atan2(nn).rem_euclid(2.0 * PI);
            let mid_origin = Vec3 {
                e: 0.5 * (a.e + b.e) + FACET_SAMPLE_OFFSET_M * ne,
                n: 0.5 * (a.n + b.n) + FACET_SAMPLE_OFFSET_M * nn,
                u: 0.5 * (prism.base_height + prism.roof_height),
            };
            let p0 = enu_vertex_to_wgs84_3d(
                origin_ll,
                Vec3 {
                    e: a.e,
                    n: a.n,
                    u: prism.base_height,
                },
            );
            let p1 = enu_vertex_to_wgs84_3d(
                origin_ll,
                Vec3 {
                    e: b.e,
                    n: b.n,
                    u: prism.base_height,
                },
            );
            let p2 = enu_vertex_to_wgs84_3d(
                origin_ll,
                Vec3 {
                    e: b.e,
                    n: b.n,
                    u: prism.roof_height,
                },
            );
            let p3 = enu_vertex_to_wgs84_3d(
                origin_ll,
                Vec3 {
                    e: a.e,
                    n: a.n,
                    u: prism.roof_height,
                },
            );
            facets.push(CandidateFacet {
                kind: SurfaceFacetKind::Facade,
                area_m2: edge_len * wall_h,
                sample_origin: mid_origin,
                orientation: SurfaceOrientation {
                    tilt_rad: FRAC_PI_2,
                    azimuth_rad,
                },
                polygon_3d: vec![p0, p1, p2, p3, p0],
            });
        }
    }

    facets
}

/// Evaluate 3D roof-facet and vertical-facade solar irradiation and rooftop PV potential.
pub fn evaluate_surface_solar(
    scene: &Scene,
    prepared: Option<&PreparedScene>,
    request: &SurfaceSolarRequest,
    terrain: Option<&TerrainInput>,
) -> OpenSunResult<SceneSurfaceSolarResult> {
    if !request.interval_minutes.is_finite()
        || request.interval_minutes < MIN_TEMPORAL_INTERVAL_MINUTES
    {
        return Err(Failure::malformed(format!(
            "intervalMinutes must be finite and >= {MIN_TEMPORAL_INTERVAL_MINUTES}, got {}",
            request.interval_minutes
        )));
    }
    if !request.start.is_finite() || !request.end.is_finite() || request.end < request.start {
        return Err(Failure::malformed(format!(
            "invalid temporal window [{}, {}]",
            request.start, request.end
        )));
    }
    if let Some(tl) = request.linke_turbidity
        && (!tl.is_finite() || tl < 1.0)
    {
        return Err(Failure::malformed(format!(
            "linke_turbidity must be finite and >= 1, got {tl}"
        )));
    }

    let step_ms = request.interval_minutes * 60_000.0;
    let estimated_samples = ((request.end - request.start) / step_ms).floor() + 1.0;
    if !estimated_samples.is_finite() || estimated_samples > (MAX_TEMPORAL_SAMPLES as f64) {
        return Err(Failure::malformed(format!(
            "temporal window requires {estimated_samples:.0} samples, exceeding maximum {MAX_TEMPORAL_SAMPLES}"
        )));
    }

    let owned_prepared;
    let prepared = match prepared {
        Some(p) => p,
        None => {
            owned_prepared = prepare_scene(scene, terrain)?;
            &owned_prepared
        }
    };

    let origin_ll = LonLatDeg {
        lon: scene.origin.lon,
        lat: scene.origin.lat,
    };
    let mut timestamps = Vec::new();
    for k in 0..=MAX_TEMPORAL_SAMPLES {
        let t = request.start + ((k as f64) * step_ms).round();
        if t > request.end {
            break;
        }
        timestamps.push(t);
    }
    let sample_count = timestamps.len();
    let mid_ts = 0.5 * (request.start + request.end);
    let dt_hours = request.interval_minutes / 60.0;
    let fast_svf = SkyViewOptions {
        azimuth_divisions: 18,
        altitude_divisions: 6,
    };

    let mut collector = LimitationCollector::default();
    collector.record_all(prepared.limitations.iter().cloned());

    let mut building_summaries = Vec::new();
    let mut min_facet_gti = f64::INFINITY;
    let mut max_facet_gti = f64::NEG_INFINITY;

    for b in &prepared.buildings {
        if let Some(target_id) = &request.building_id
            && &b.id != target_id
        {
            continue;
        }

        let candidates = collect_building_facets(origin_ll, b);
        let mut evaluated = Vec::with_capacity(candidates.len());

        let mut roof_area_m2 = 0.0_f64;
        let mut roof_weighted_gti = 0.0_f64;
        let mut roof_best_gti = 0.0_f64;
        let mut facade_area_m2 = 0.0_f64;
        let mut facade_weighted_gti = 0.0_f64;

        for (facet_index, cand) in candidates.into_iter().enumerate() {
            let sample_ll = enu_to_lon_lat(
                origin_ll,
                Vec2 {
                    e: cand.sample_origin.e,
                    n: cand.sample_origin.n,
                },
            );
            let ground_m = ground_elevation(terrain, sample_ll.lon, sample_ll.lat)?;
            let observer = Observer {
                lon: sample_ll.lon,
                lat: sample_ll.lat,
                height_above_ground: (cand.sample_origin.u - ground_m).max(0.0),
                surface: Some(cand.orientation),
                linke_turbidity: request.linke_turbidity,
            };
            let svf = sky_view_with_prepared(
                prepared,
                cand.sample_origin,
                &observer,
                Some(mid_ts),
                fast_svf,
                terrain,
            )?;
            let svf_pair = (svf.svf_horizontal, svf.svf_surface);
            let sample_ctx = SampleContext {
                prepared,
                origin: cand.sample_origin,
                ground_m,
                observer: &observer,
                terrain,
            };

            let mut sunny_samples = 0_usize;
            let mut sum_direct_wm2 = 0.0_f64;
            let mut sum_gti_wm2 = 0.0_f64;
            for &t in &timestamps {
                let resolved =
                    resolve_sun_at_coords(sample_ll.lon, sample_ll.lat, When::Timestamp(t))?;
                let v = visibility_sample_only(&sample_ctx, resolved, svf_pair, false)?;
                collector.record_all(v.limitations);
                if v.sunny {
                    sunny_samples += 1;
                }
                sum_direct_wm2 += v.direct_irradiance_wm2;
                sum_gti_wm2 += v.gti_wm2;
            }

            let direct_sun_hours = (sunny_samples as f64) * dt_hours;
            let direct_wh = sum_direct_wm2 * dt_hours;
            let global_wh = sum_gti_wm2 * dt_hours;
            let specific_pv = pv_yield_kwh_from_irradiation_wh(global_wh, PvSpec::default())
                .map_err(Failure::malformed)?;

            min_facet_gti = min_facet_gti.min(global_wh);
            max_facet_gti = max_facet_gti.max(global_wh);

            match cand.kind {
                SurfaceFacetKind::Roof => {
                    roof_area_m2 += cand.area_m2;
                    roof_weighted_gti += global_wh * cand.area_m2;
                    roof_best_gti = roof_best_gti.max(global_wh);
                }
                SurfaceFacetKind::Facade => {
                    facade_area_m2 += cand.area_m2;
                    facade_weighted_gti += global_wh * cand.area_m2;
                }
            }

            evaluated.push(SurfaceFacetSolar {
                building_id: b.id.clone(),
                facet_index,
                kind: cand.kind,
                area_m2: cand.area_m2,
                tilt_deg: cand.orientation.tilt_rad.to_degrees(),
                azimuth_deg: cand.orientation.azimuth_rad.to_degrees(),
                polygon_3d: cand.polygon_3d,
                svf_surface: svf.svf_surface,
                direct_sun_hours,
                direct_irradiation_wh_per_m2: direct_wh,
                global_irradiation_wh_per_m2: global_wh,
                specific_pv_yield_kwh_per_kwp: specific_pv,
            });
        }

        // Viable rooftop PV facets: roof surfaces receiving at least 50% of the building's best roof GTI.
        let pv_threshold = 0.5 * roof_best_gti;
        let mut viable_pv_area_m2 = 0.0_f64;
        let mut estimated_pv_yield_kwh = 0.0_f64;
        for f in &evaluated {
            if f.kind == SurfaceFacetKind::Roof && f.global_irradiation_wh_per_m2 >= pv_threshold {
                let facet_kwp = f.area_m2 * ROOF_PV_DENSITY_KWP_PER_M2;
                viable_pv_area_m2 += f.area_m2;
                estimated_pv_yield_kwh += facet_kwp * f.specific_pv_yield_kwh_per_kwp;
            }
        }

        building_summaries.push(BuildingSolarSummary {
            building_id: b.id.clone(),
            roof_area_m2,
            facade_area_m2,
            roof_mean_gti_wh_per_m2: if roof_area_m2 > 0.0 {
                roof_weighted_gti / roof_area_m2
            } else {
                0.0
            },
            roof_best_gti_wh_per_m2: roof_best_gti,
            facade_mean_gti_wh_per_m2: if facade_area_m2 > 0.0 {
                facade_weighted_gti / facade_area_m2
            } else {
                0.0
            },
            estimated_pv_capacity_kwp: viable_pv_area_m2 * ROOF_PV_DENSITY_KWP_PER_M2,
            estimated_pv_yield_kwh,
            facets: evaluated,
        });
    }

    if min_facet_gti == f64::INFINITY {
        min_facet_gti = 0.0;
        max_facet_gti = 0.0;
    }

    let tl = request.linke_turbidity.unwrap_or(DEFAULT_LINKE_TURBIDITY);
    collector.record(Failure::limitation(format!(
        "3D roof and facade GTI uses clear-sky Ineichen-Perez (T_L = {tl:.1}, albedo = {DEFAULT_ALBEDO:.2}) and 0.20 kWp/m² PV module density"
    )));

    Ok(SceneSurfaceSolarResult {
        buildings: building_summaries,
        min_facet_gti_wh_per_m2: min_facet_gti,
        max_facet_gti_wh_per_m2: max_facet_gti,
        sample_count,
        limitations: collector.finish(sample_count),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensun_data_model::{
        BuildingObstacle, DataQualityLevel, DataSourceRef, Footprint, HeightQuality, RoofResult,
        RoofShape, SceneOrigin, Source, data_quality,
    };

    #[test]
    fn gabled_3d_roof_and_facade_solar_ranks_south_above_north() {
        let origin = SceneOrigin {
            lon: 11.5756,
            lat: 48.1372,
        };
        let origin_ll = LonLatDeg {
            lon: origin.lon,
            lat: origin.lat,
        };
        let pt = |e: f64, n: f64| -> [f64; 2] {
            let ll = enu_to_lon_lat(origin_ll, Vec2 { e, n });
            [ll.lon, ll.lat]
        };
        let sw = pt(-6.0, -5.0);
        let se = pt(6.0, -5.0);
        let ne = pt(6.0, 5.0);
        let nw = pt(-6.0, 5.0);
        let rw = pt(-6.0, 0.0);
        let re = pt(6.0, 0.0);

        let src = DataSourceRef::new("cityjson", Some("lod2-1".to_string()));
        let building = BuildingObstacle {
            id: "lod2-house".to_string(),
            footprint: Footprint::Polygon(vec![vec![
                sw.to_vec(),
                se.to_vec(),
                ne.to_vec(),
                nw.to_vec(),
                sw.to_vec(),
            ]]),
            base_height: 0.0,
            roof_height: 6.0,
            height_quality: HeightQuality::Surveyed,
            source: Source {
                provider: "cityjson".to_string(),
                source_id: "lod2-1".to_string(),
            },
            quality: None,
            height_method: None,
            roof: Some(RoofResult {
                shape: RoofShape::Gabled,
                ridge_height: Some(9.5),
                quality: data_quality(DataQualityLevel::Authoritative, src, vec![], vec![]),
                faces_3d: vec![
                    vec![vec![
                        vec![sw[0], sw[1], 6.0],
                        vec![se[0], se[1], 6.0],
                        vec![re[0], re[1], 9.5],
                        vec![rw[0], rw[1], 9.5],
                        vec![sw[0], sw[1], 6.0],
                    ]],
                    vec![vec![
                        vec![ne[0], ne[1], 6.0],
                        vec![nw[0], nw[1], 6.0],
                        vec![rw[0], rw[1], 9.5],
                        vec![re[0], re[1], 9.5],
                        vec![ne[0], ne[1], 6.0],
                    ]],
                ],
            }),
            conflicts: None,
            merged_from: None,
        };
        let scene = Scene {
            origin,
            buildings: vec![building],
            vegetation: vec![],
            terrain: None,
        };

        // Spring equinox (2026-03-20): low sun accentuates South vs North pitch difference.
        let res = evaluate_surface_solar(
            &scene,
            None,
            &SurfaceSolarRequest {
                building_id: None,
                start: 1_773_964_800_000.0,
                end: 1_774_051_200_000.0,
                interval_minutes: 30.0,
                linke_turbidity: None,
            },
            None,
        )
        .unwrap();

        assert_eq!(res.buildings.len(), 1);
        let summary = &res.buildings[0];
        let south_roof_gti: f64 = summary
            .facets
            .iter()
            .filter(|f| f.kind == SurfaceFacetKind::Roof && (f.azimuth_deg - 180.0).abs() < 5.0)
            .map(|f| f.global_irradiation_wh_per_m2)
            .fold(0.0, f64::max);
        let north_roof_gti: f64 = summary
            .facets
            .iter()
            .filter(|f| {
                f.kind == SurfaceFacetKind::Roof && (f.azimuth_deg < 5.0 || f.azimuth_deg > 355.0)
            })
            .map(|f| f.global_irradiation_wh_per_m2)
            .fold(0.0, f64::max);
        assert!(
            south_roof_gti > north_roof_gti * 1.5,
            "south roof ({south_roof_gti}) must exceed north roof ({north_roof_gti})"
        );

        let south_wall = summary
            .facets
            .iter()
            .find(|f| f.kind == SurfaceFacetKind::Facade && (f.azimuth_deg - 180.0).abs() < 5.0)
            .unwrap();
        let north_wall = summary
            .facets
            .iter()
            .find(|f| {
                f.kind == SurfaceFacetKind::Facade && (f.azimuth_deg < 5.0 || f.azimuth_deg > 355.0)
            })
            .unwrap();
        assert!(
            south_wall.global_irradiation_wh_per_m2 > north_wall.global_irradiation_wh_per_m2 * 2.0
        );
        assert!(
            north_wall.global_irradiation_wh_per_m2 > 0.0,
            "north wall still receives diffuse + ground-reflected GTI"
        );
        assert!(summary.estimated_pv_capacity_kwp > 10.0);
        assert!(summary.estimated_pv_yield_kwh > 0.0);
    }
}
