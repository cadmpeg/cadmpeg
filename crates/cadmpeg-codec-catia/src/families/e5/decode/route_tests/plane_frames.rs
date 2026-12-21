// SPDX-License-Identifier: Apache-2.0

use crate::families::e5::decode::{
    fit_e5_plane_axes, fit_rank_one_e5_plane_axes, EPS_E5_DECODE_EXACT_GEOMETRY,
};
use crate::families::e5::graph::E5BoundEntry;
use crate::families::e5::graph::E5Bounds;
use crate::families::e5::graph::{E5Edge, E5Face, E5Loop, E5Pcurve, E5Topology};
use crate::families::e5::records::E5Surface;
use crate::families::e5::tests::e5_loop_members;
use crate::test_support::test_b5::finite;
use crate::test_support::test_b5::finite_lane;
use crate::test_support::test_b5::{finite_pair, point};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::units::FiniteVector;
use std::collections::BTreeMap;

fn uv(values: [f64; 2]) -> FiniteVector<2> {
    FiniteVector::new(values).expect("finite fixture pair")
}

#[test]
fn plane_axis_fit_is_uv_scale_independent() {
    for scale in [2.0, 1e-200] {
        let pairs = [
            (uv([scale, 0.0]), point([scale, 0.0, 0.0])),
            (uv([0.0, scale]), point([0.0, scale, 0.0])),
            (uv([scale, scale]), point([scale, scale, 0.0])),
        ];
        let (u_axis, v_axis, residual) =
            fit_e5_plane_axes(point([0.0; 3]), &pairs).expect("full-rank frame");
        assert!(residual <= scale * EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!((u_axis.x - 1.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!(u_axis.y.abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!(u_axis.z.abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!(v_axis.x.abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!((v_axis.y - 1.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!(v_axis.z.abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
    }
}

#[test]
fn rank_one_plane_endpoints_complete_with_known_normal() {
    for scale in [2.0, 1e-200] {
        let pairs = [
            (uv([0.0, -scale]), point([-scale, 0.0, 0.0])),
            (uv([0.0, scale]), point([scale, 0.0, 0.0])),
        ];
        let (u_axis, v_axis, residual) =
            fit_rank_one_e5_plane_axes(point([0.0; 3]), &pairs, Vector3::new(0.0, 1.0, 0.0))
                .expect("rank-one frame");
        assert!(residual <= scale * EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!((v_axis.x - 1.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!((u_axis.z - 1.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
    }
}

#[test]
fn plane_axis_fit_rejects_numerically_rank_one_uv_data() {
    let tiny = 1e-15;
    let pairs = [
        (uv([tiny, -20.0]), point([-20.0, 0.0, 0.0])),
        (uv([tiny, 20.0]), point([20.0, 0.0, 0.0])),
        (uv([-tiny, -7.5]), point([-7.5, 0.0, 0.0])),
        (uv([tiny, 7.5]), point([7.5, 0.0, 0.0])),
    ];
    assert!(fit_e5_plane_axes(point([0.0; 3]), &pairs).is_none());
    let (_, _, residual) =
        fit_rank_one_e5_plane_axes(point([0.0; 3]), &pairs, Vector3::new(0.0, 1.0, 0.0))
            .expect("rank-one frame");
    assert!(residual < EPS_E5_DECODE_EXACT_GEOMETRY);
}

#[test]
fn e5_uv_rank_detection_ignores_roundoff_transverse_components() {
    assert!(!super::super::e5_uv_vectors_are_independent(
        uv([1e-15, -20.0]),
        uv([-1e-15, 20.0]),
    ));
    assert!(super::super::e5_uv_vectors_are_independent(
        uv([1.0, 0.0]),
        uv([0.0, 1.0])
    ));
}

#[test]
fn e5_plane_solver_uses_known_normal_and_canonical_sign_for_rank_one_uv() {
    let tiny = 1e-15;
    let mut edges = BTreeMap::new();
    let mut pcurves = BTreeMap::new();
    let mut add_segment = |edge_ref: u32,
                           pcurve_ref: u32,
                           start_vertex: u32,
                           end_vertex: u32,
                           start: [f64; 2],
                           end: [f64; 2]| {
        edges.insert(
            edge_ref,
            E5Edge {
                support: 0,
                start_vertex,
                end_vertex,
                parameter_start: 100 + edge_ref,
                parameter_end: 200 + edge_ref,
            },
        );
        pcurves.insert(
            pcurve_ref,
            E5Pcurve::Line {
                surface: 100,
                origin: finite_pair(start),
                direction: finite_pair([end[0] - start[0], end[1] - start[1]]),
                range: finite_pair([0.0, 1.0]),
            },
        );
    };
    add_segment(3, 1, 10, 11, [tiny, -20.0], [tiny, 20.0]);
    add_segment(4, 2, 12, 13, [-tiny, -7.5], [-tiny, 7.5]);
    let topology = E5Topology {
        bodies: Vec::new(),
        faces: vec![E5Face {
            record_id: 1,
            surface: 100,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![E5Loop {
                record_id: 2,
                surface: 100,
                members: e5_loop_members(&[1, 2], &[3, 4], &[false, false]),
                oriented_members: None,
                outer: true,
                absolute_orientation: crate::families::e5::graph::Sign::Positive,
            }],
        }],
        edges,
        pcurves,
        bounds: BTreeMap::from([
            (
                103,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 1,
                        parameter: finite(0.0),
                        code: 1,
                    }],
                },
            ),
            (
                203,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 1,
                        parameter: finite(1.0),
                        code: 1,
                    }],
                },
            ),
            (
                104,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 2,
                        parameter: finite(0.0),
                        code: 1,
                    }],
                },
            ),
            (
                204,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 2,
                        parameter: finite(1.0),
                        code: 1,
                    }],
                },
            ),
        ]),
        curve_supports: BTreeMap::new(),
        vertex_refs: vec![10, 11, 12, 13],
    };
    let points = vec![
        point([20.0, 0.0, 0.0]),
        point([-20.0, 0.0, 0.0]),
        point([7.5, 0.0, 0.0]),
        point([-7.5, 0.0, 0.0]),
    ];
    let (normal, u_axis, uv_scale) = crate::test_support::with_service_context(|ctx| {
        super::super::solve_e5_plane_frame(
            ctx,
            100,
            point([0.0, 0.0, 0.0]),
            &topology,
            &points,
            Some(Vector3::new(0.0, 1.0, 0.0)),
        )
    })
    .expect("solve E5 plane frame")
    .expect("rank-one plane frame");
    assert!(normal.as_raw().dot(Vector3::new(0.0, 1.0, 0.0)) > 1.0 - EPS_E5_DECODE_EXACT_GEOMETRY);
    assert!(u_axis.as_raw().dot(Vector3::new(0.0, 0.0, 1.0)) > 1.0 - EPS_E5_DECODE_EXACT_GEOMETRY);
    assert_eq!(uv_scale, finite_pair([-1.0, -1.0]));
}

#[test]
fn e5_plane_solver_rechecks_the_returned_unit_frame() {
    let sites = [[1.0, 1.0], [3.0, 1.0], [3.0, 4.0], [1.0, 4.0]];
    let mut edges = BTreeMap::new();
    let mut pcurves = BTreeMap::new();
    for index in 0..4 {
        let next = (index + 1) % 4;
        let key = u32::try_from(index).expect("fixture value fits u32");
        edges.insert(
            key,
            E5Edge {
                support: 0,
                start_vertex: key,
                end_vertex: u32::try_from(next).expect("fixture value fits u32"),
                parameter_start: 100 + key,
                parameter_end: 200 + key,
            },
        );
        pcurves.insert(
            key,
            E5Pcurve::Line {
                surface: 100,
                origin: finite_pair(sites[index]),
                direction: finite_pair([
                    sites[next][0] - sites[index][0],
                    sites[next][1] - sites[index][1],
                ]),
                range: finite_pair([0.0, 1.0]),
            },
        );
    }
    let topology = E5Topology {
        bodies: Vec::new(),
        faces: vec![E5Face {
            record_id: 1,
            surface: 100,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![E5Loop {
                record_id: 2,
                surface: 100,
                members: e5_loop_members(&[0, 1, 2, 3], &[0, 1, 2, 3], &[false; 4]),
                oriented_members: None,
                outer: true,
                absolute_orientation: crate::families::e5::graph::Sign::Positive,
            }],
        }],
        edges,
        pcurves,
        bounds: (0u32..4)
            .flat_map(|key| {
                [
                    (
                        100 + key,
                        E5Bounds {
                            entries: vec![E5BoundEntry {
                                representation: key,
                                parameter: finite(0.0),
                                code: 1,
                            }],
                        },
                    ),
                    (
                        200 + key,
                        E5Bounds {
                            entries: vec![E5BoundEntry {
                                representation: key,
                                parameter: finite(1.0),
                                code: 1,
                            }],
                        },
                    ),
                ]
            })
            .collect(),
        curve_supports: BTreeMap::new(),
        vertex_refs: vec![0, 1, 2, 3],
    };
    for scale in [1.0, 2.0] {
        let points = sites.map(|[u, v]| point([u * scale, v * scale, 0.0]));
        let result = crate::test_support::with_service_context(|ctx| {
            super::super::solve_e5_plane_frame(
                ctx,
                100,
                point([0.0; 3]),
                &topology,
                &points,
                Some(Vector3::new(0.0, 0.0, 1.0)),
            )
        })
        .expect("solve E5 plane frame");
        if scale == 1.0 {
            let (normal, u_axis, uv_scale) = result.expect("unit plane chart");
            let v_axis = normal.as_raw().cross(*u_axis.as_raw());
            for ([u, v], expected) in sites.into_iter().zip(points) {
                let mapped = u_axis.as_raw().scale(u * uv_scale[0].get())
                    + v_axis.scale(v * uv_scale[1].get());
                assert!(
                    crate::math::distance(<[f64; 3]>::from(mapped), expected.get().into())
                        < EPS_E5_DECODE_EXACT_GEOMETRY
                );
            }
        } else {
            assert!(
                result.is_none(),
                "normalizing scale-two axes would move the endpoints"
            );
        }
    }
}

#[test]
fn plane_frame_residual_rejects_nonfinite_predictions() {
    let residual = super::super::plane_frame_residual(
        [0.0; 3],
        &[(uv([f64::MAX, f64::MAX]), point([0.0, 0.0, 0.0]))],
        Vector3::new(f64::MAX, 0.0, 0.0),
        Vector3::new(-f64::MAX, 0.0, 0.0),
    );
    assert_eq!(residual, f64::INFINITY);
}

#[test]
fn e5_native_uv_endpoints_hand_back_admitted_pairs() {
    let line = |direction: [f64; 2]| E5Pcurve::Line {
        surface: 100,
        origin: finite_pair([1.0, 2.0]),
        direction: finite_pair(direction),
        range: finite_pair([0.0, 2.0]),
    };
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::e5_native_uv_endpoints(
            ctx,
            &line([3.0, -1.0]),
            [0.0, 2.0],
        ))
        .expect("compute the E5 native UV endpoints"),
        Some([uv([1.0, 2.0]), uv([7.0, 0.0])])
    );
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::e5_native_uv_endpoints(
            ctx,
            &line([f64::MAX, 0.0]),
            [0.0, 2.0],
        ))
        .expect("compute the E5 native UV endpoints"),
        None
    );
}

#[test]
fn e5_native_uv_endpoints_evaluate_a_linear_nurbs_pcurve() {
    let pcurve = E5Pcurve::Nurbs {
        surface: 100,
        degree: 1,
        knots: finite_lane(&[0.0, 0.0, 1.0, 1.0]),
        control_points: vec![finite_pair([0.0, 0.0]), finite_pair([1.0, 1.0])],
        range: finite_pair([0.0, 1.0]),
    };
    assert!(
        crate::test_support::with_service_context(|ctx| super::super::e5_native_uv_endpoints(
            ctx,
            &pcurve,
            [0.0, 1.0]
        ))
        .expect("compute the E5 native UV endpoints")
        .is_some()
    );
}

#[test]
fn e5_vertices_derive_from_line_pcurve_bounds_on_a_plane() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;
    let topology = E5Topology {
        bodies: Vec::new(),
        faces: vec![E5Face {
            record_id: 1,
            surface: 100,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![E5Loop {
                record_id: 2,
                surface: 100,
                members: e5_loop_members(&[20], &[10], &[false]),
                oriented_members: None,
                outer: true,
                absolute_orientation: crate::families::e5::graph::Sign::Positive,
            }],
        }],
        edges: BTreeMap::from([(
            10,
            E5Edge {
                support: 0,
                start_vertex: 1,
                end_vertex: 2,
                parameter_start: 30,
                parameter_end: 31,
            },
        )]),
        pcurves: BTreeMap::from([(
            20,
            E5Pcurve::Line {
                surface: 100,
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
                range: finite_pair([0.0, 1.0]),
            },
        )]),
        bounds: BTreeMap::from([
            (
                30,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 20,
                        parameter: finite(0.0),
                        code: 1,
                    }],
                },
            ),
            (
                31,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 20,
                        parameter: finite(1.0),
                        code: 1,
                    }],
                },
            ),
        ]),
        curve_supports: BTreeMap::new(),
        vertex_refs: vec![1, 2],
    };
    let surface = E5Surface {
        pos: 0,
        record_id: 100,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid plane fixture"),
        )),
        uv_scale: finite_pair([1.0, 1.0]),
    };
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            std::slice::from_ref(&surface),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Some(vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)])
    );
}

#[test]
fn e5_vertices_derive_from_bound_parameters_outside_the_native_range() {
    use cadmpeg_ir::math::Point3;
    let mut topology = plane_line_topology();
    topology.pcurves.insert(
        20,
        E5Pcurve::Line {
            surface: 100,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, 1.0]),
        },
    );
    topology.bounds.insert(
        30,
        E5Bounds {
            entries: vec![E5BoundEntry {
                representation: 20,
                parameter: finite(-1.0),
                code: 1,
            }],
        },
    );
    topology.bounds.insert(
        31,
        E5Bounds {
            entries: vec![E5BoundEntry {
                representation: 20,
                parameter: finite(3.0),
                code: 1,
            }],
        },
    );
    let surface = xy_plane();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            std::slice::from_ref(&surface),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Some(vec![
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(3.0, 0.0, 0.0)
        ])
    );
}

#[test]
fn e5_one_sided_bounds_on_sibling_occurrences_fix_both_vertices() {
    use cadmpeg_ir::math::Point3;
    let mut topology = plane_line_topology();
    topology.faces.push(E5Face {
        record_id: 3,
        surface: 100,
        trailer_sign: crate::families::e5::graph::Sign::Positive,
        loops: vec![E5Loop {
            record_id: 4,
            surface: 100,
            members: e5_loop_members(&[21], &[10], &[true]),
            oriented_members: None,
            outer: true,
            absolute_orientation: crate::families::e5::graph::Sign::Positive,
        }],
    });
    topology.pcurves.insert(
        21,
        E5Pcurve::Line {
            surface: 100,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, 4.0]),
        },
    );
    topology.bounds.insert(
        30,
        E5Bounds {
            entries: vec![E5BoundEntry {
                representation: 20,
                parameter: finite(0.0),
                code: 1,
            }],
        },
    );
    topology.bounds.insert(
        31,
        E5Bounds {
            entries: vec![E5BoundEntry {
                representation: 21,
                parameter: finite(1.0),
                code: 1,
            }],
        },
    );
    let surface = xy_plane();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            std::slice::from_ref(&surface),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Some(vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)])
    );
}

#[test]
fn e5_vertices_without_a_named_bound_stay_unresolved() {
    let mut topology = plane_line_topology();
    topology.bounds.clear();
    let surface = xy_plane();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            std::slice::from_ref(&surface),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        None
    );
}

#[test]
fn e5_unbound_edge_follows_a_vertex_fixed_by_a_named_bound() {
    use cadmpeg_ir::math::Point3;
    let mut topology = plane_line_topology();
    topology.faces[0].loops[0].members = e5_loop_members(&[20, 21], &[10, 11], &[false, false]);
    topology.edges.insert(
        11,
        E5Edge {
            support: 0,
            start_vertex: 2,
            end_vertex: 3,
            parameter_start: 40,
            parameter_end: 41,
        },
    );
    topology.pcurves.insert(
        21,
        E5Pcurve::Line {
            surface: 100,
            origin: finite_pair([2.0, 0.0]),
            direction: finite_pair([-1.0, 0.0]),
            range: finite_pair([0.0, 1.0]),
        },
    );
    topology.vertex_refs = vec![1, 2, 3];
    let surface = xy_plane();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            std::slice::from_ref(&surface),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Some(vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
        ])
    );
}

fn xy_plane() -> E5Surface {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;
    E5Surface {
        pos: 0,
        record_id: 100,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid plane fixture"),
        )),
        uv_scale: finite_pair([1.0, 1.0]),
    }
}

fn plane_line_topology() -> E5Topology {
    E5Topology {
        bodies: Vec::new(),
        faces: vec![E5Face {
            record_id: 1,
            surface: 100,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![E5Loop {
                record_id: 2,
                surface: 100,
                members: e5_loop_members(&[20], &[10], &[false]),
                oriented_members: None,
                outer: true,
                absolute_orientation: crate::families::e5::graph::Sign::Positive,
            }],
        }],
        edges: BTreeMap::from([(
            10,
            E5Edge {
                support: 0,
                start_vertex: 1,
                end_vertex: 2,
                parameter_start: 30,
                parameter_end: 31,
            },
        )]),
        pcurves: BTreeMap::from([(
            20,
            E5Pcurve::Line {
                surface: 100,
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
                range: finite_pair([0.0, 1.0]),
            },
        )]),
        bounds: BTreeMap::from([
            (
                30,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 20,
                        parameter: finite(0.0),
                        code: 1,
                    }],
                },
            ),
            (
                31,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 20,
                        parameter: finite(1.0),
                        code: 1,
                    }],
                },
            ),
        ]),
        curve_supports: BTreeMap::new(),
        vertex_refs: vec![1, 2],
    }
}

#[test]
fn e5_plane_stored_chart_uses_the_solver_sign_gauge() {
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::units::UnitVector3;

    let (normal, u_axis, uv_scale) = super::super::stored_plane_chart(
        UnitVector3::new(Vector3::new(-1.0, 0.0, 0.0)).expect("unit axis"),
        UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).expect("unit axis"),
    )
    .expect("stored chart");
    assert!(normal.as_raw().dot(Vector3::new(0.0, 0.0, -1.0)) > 1.0 - EPS_E5_DECODE_EXACT_GEOMETRY);
    assert!(u_axis.as_raw().dot(Vector3::new(1.0, 0.0, 0.0)) > 1.0 - EPS_E5_DECODE_EXACT_GEOMETRY);
    assert_eq!(uv_scale, [FiniteReal::ONE.negated(); 2]);
}
