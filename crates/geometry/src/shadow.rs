//! Planar shadow projection of a vertical prism onto horizontal plane `u = plane_height`.

use crate::{EPS_LENGTH, EPS_SIN, PolygonWithHoles, Prism, Vec2, Vec3, point_in_polygon};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShadowSkipReason {
    SunAtOrBelowMinAltitude,
    PrismAtOrBelowPlane,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PrismShadow {
    Shadow { pieces: Vec<PolygonWithHoles> },
    None { reason: ShadowSkipReason },
}

pub fn project_prism_shadow(prism: &Prism, sun_dir: Vec3, plane_height: f64) -> PrismShadow {
    if sun_dir.u <= EPS_SIN {
        return PrismShadow::None {
            reason: ShadowSkipReason::SunAtOrBelowMinAltitude,
        };
    }
    if prism.roof_height <= plane_height + EPS_LENGTH {
        return PrismShadow::None {
            reason: ShadowSkipReason::PrismAtOrBelowPlane,
        };
    }
    let base = prism.base_height.max(plane_height);

    let offset_at = |height: f64| -> Vec2 {
        let k = (height - plane_height) / sun_dir.u;
        Vec2 {
            e: -sun_dir.e * k,
            n: -sun_dir.n * k,
        }
    };
    let base_offset = offset_at(base);
    let roof_offset = offset_at(prism.roof_height);

    let shift = |ring: &[Vec2], by: Vec2| -> Vec<Vec2> {
        ring.iter()
            .map(|v| Vec2 {
                e: v.e + by.e,
                n: v.n + by.n,
            })
            .collect()
    };

    let mut pieces = vec![
        PolygonWithHoles {
            outer: shift(&prism.footprint.outer, base_offset),
            holes: prism
                .footprint
                .holes
                .iter()
                .map(|h| shift(h, base_offset))
                .collect(),
        },
        PolygonWithHoles {
            outer: shift(&prism.footprint.outer, roof_offset),
            holes: prism
                .footprint
                .holes
                .iter()
                .map(|h| shift(h, roof_offset))
                .collect(),
        },
    ];

    let mut sweep = |ring: &[Vec2]| {
        if ring.is_empty() {
            return;
        }
        let mut j = ring.len() - 1;
        for i in 0..ring.len() {
            let a = ring[j];
            let b = ring[i];
            pieces.push(PolygonWithHoles {
                outer: vec![
                    Vec2 {
                        e: a.e + base_offset.e,
                        n: a.n + base_offset.n,
                    },
                    Vec2 {
                        e: b.e + base_offset.e,
                        n: b.n + base_offset.n,
                    },
                    Vec2 {
                        e: b.e + roof_offset.e,
                        n: b.n + roof_offset.n,
                    },
                    Vec2 {
                        e: a.e + roof_offset.e,
                        n: a.n + roof_offset.n,
                    },
                ],
                holes: Vec::new(),
            });
            j = i;
        }
    };

    sweep(&prism.footprint.outer);
    for hole in &prism.footprint.holes {
        sweep(hole);
    }

    PrismShadow::Shadow { pieces }
}

pub fn point_in_projected_shadow(shadow: &PrismShadow, p: Vec2) -> bool {
    match shadow {
        PrismShadow::None { .. } => false,
        PrismShadow::Shadow { pieces } => pieces.iter().any(|piece| point_in_polygon(piece, p)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LonLatDeg, RayHit, enu_to_lon_lat, lon_lat_to_enu, ray_vs_prism, signed_area};
    use std::f64::consts::PI;

    #[test]
    fn enu_round_trip_sub_millimetre_at_1km() {
        let origins = [
            LonLatDeg {
                lon: 13.4,
                lat: 52.5,
            },
            LonLatDeg { lon: 0.0, lat: 0.0 },
            LonLatDeg {
                lon: -70.6,
                lat: -33.5,
            },
            LonLatDeg {
                lon: 15.6,
                lat: 78.2,
            },
        ];
        for origin in origins {
            for k in 0..16 {
                let angle = (k as f64) * PI / 8.0;
                let target = Vec2 {
                    e: 1000.0 * angle.sin(),
                    n: 1000.0 * angle.cos(),
                };
                let ll = enu_to_lon_lat(origin, target);
                let back = lon_lat_to_enu(origin, ll);
                let err = ((back.e - target.e).powi(2) + (back.n - target.n).powi(2)).sqrt();
                assert!(err < 1e-4, "round-trip err {err} at {origin:?}");
            }
        }
    }

    #[test]
    fn polygon_holes_and_area() {
        let square = PolygonWithHoles {
            outer: vec![
                Vec2 { e: -5.0, n: -5.0 },
                Vec2 { e: 5.0, n: -5.0 },
                Vec2 { e: 5.0, n: 5.0 },
                Vec2 { e: -5.0, n: 5.0 },
            ],
            holes: vec![vec![
                Vec2 { e: -2.0, n: -2.0 },
                Vec2 { e: 2.0, n: -2.0 },
                Vec2 { e: 2.0, n: 2.0 },
                Vec2 { e: -2.0, n: 2.0 },
            ]],
        };
        assert!((signed_area(&square.outer) - 100.0).abs() < 1e-9);
        assert!(point_in_polygon(&square, Vec2 { e: 4.0, n: 0.0 }));
        assert!(!point_in_polygon(&square, Vec2 { e: 0.0, n: 0.0 })); // inside hole
        assert!(point_in_polygon(&square, Vec2 { e: 2.0, n: 0.0 })); // on hole boundary
    }

    #[test]
    fn ray_and_shadow_analytic_10m_cube() {
        let cube = Prism {
            footprint: PolygonWithHoles {
                outer: vec![
                    Vec2 { e: -5.0, n: -5.0 },
                    Vec2 { e: 5.0, n: -5.0 },
                    Vec2 { e: 5.0, n: 5.0 },
                    Vec2 { e: -5.0, n: 5.0 },
                ],
                holes: Vec::new(),
            },
            base_height: 0.0,
            roof_height: 10.0,
        };
        // Sun at 45 deg due south -> ray points (0, -cos45, +sin45)
        let s = (PI / 4.0).sin();
        let sun_dir = Vec3 {
            e: 0.0,
            n: -s,
            u: s,
        };
        assert!(matches!(
            ray_vs_prism(
                Vec3 {
                    e: 0.0,
                    n: 14.0,
                    u: 0.0
                },
                sun_dir,
                &cube
            ),
            RayHit::Hit { .. }
        ));
        assert_eq!(
            ray_vs_prism(
                Vec3 {
                    e: 0.0,
                    n: 16.0,
                    u: 0.0
                },
                sun_dir,
                &cube
            ),
            RayHit::Miss
        );
        // Standing on roof looking up never self-occludes
        assert_eq!(
            ray_vs_prism(
                Vec3 {
                    e: 0.0,
                    n: 0.0,
                    u: 10.0
                },
                sun_dir,
                &cube
            ),
            RayHit::Miss
        );

        let shadow = project_prism_shadow(&cube, sun_dir, 0.0);
        assert!(point_in_projected_shadow(&shadow, Vec2 { e: 0.0, n: 14.0 }));
        assert!(!point_in_projected_shadow(
            &shadow,
            Vec2 { e: 0.0, n: 16.0 }
        ));
    }
}
