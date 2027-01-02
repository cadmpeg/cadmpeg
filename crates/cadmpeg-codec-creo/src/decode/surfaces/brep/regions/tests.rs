// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;

use crate::decode::analytic::pcurves::NativePcurveCandidates;
use crate::topology::HalfEdgeId;

use super::super::NativeCurveEvidence;
use super::{
    arcs_cross, crosses_itself, group_polygons, outer_region, partition, segment_arc_crosses,
    simple_polygon, straight_loop_crosses_itself, CircularArc, PolygonExtent, PolygonGroupMode,
    EPS_REGION,
};

#[test]
fn disjoint_planar_regions_keep_each_hole_with_its_outer_ring() {
    for overlap in [false, true] {
        let mut curves = Vec::new();
        let mut vertices = BTreeMap::new();
        let mut bindings = Vec::new();
        let mut loops = Vec::new();
        let mut next_curve = 1u32;
        let mut next_vertex = 1u32;
        for origin in [0.0, if overlap { 3.0 } else { 10.0 }] {
            let points = [
                [origin, 0.0, 0.0],
                [origin + 4.0, 0.0, 0.0],
                [origin + 4.0, 4.0, 0.0],
                [origin, 4.0, 0.0],
            ];
            let mut half_edges = Vec::new();
            let first_vertex = next_vertex;
            for (index, point) in points.iter().enumerate() {
                let end = points[(index + 1) % points.len()];
                let edge = HalfEdgeId {
                    curve_id: next_curve,
                    side: crate::topology::Side::Zero,
                };
                half_edges.push(edge);
                vertices.insert(next_vertex, *point);
                bindings.push(crate::topology::HalfEdgeVertexIncidence {
                    half_edge: edge,
                    start_vertex_id: NonZeroU32::new(next_vertex).expect("vertex"),
                    end_vertex_id: NonZeroU32::new(
                        first_vertex + u32::try_from((index + 1) % 4).expect("index"),
                    ),
                });
                let direction = Point3::from(end)
                    .vector_from(Point3::from(*point))
                    .unit()
                    .expect("direction");
                curves.push(Curve::new(
                    CurveId::compose(&crate::identity::VISIBGEOM_CURVE, next_curve),
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        LineCurve::try_new(Point3::from(*point), direction).expect("line"),
                    )),
                ));
                next_curve += 1;
                next_vertex += 1;
            }
            loops.push(crate::test_support::closed_loop(
                NonZeroU32::new(1),
                half_edges,
            ));
            let center = origin + 2.0;
            let start_vertex = next_vertex;
            vertices.insert(start_vertex, [center + 0.5, 2.0, 0.0]);
            vertices.insert(start_vertex + 1, [center - 0.5, 2.0, 0.0]);
            let mut hole_edges = Vec::new();
            for half in 0..2u32 {
                let edge = HalfEdgeId {
                    curve_id: next_curve,
                    side: crate::topology::Side::Zero,
                };
                hole_edges.push(edge);
                bindings.push(crate::topology::HalfEdgeVertexIncidence {
                    half_edge: edge,
                    start_vertex_id: NonZeroU32::new(start_vertex + half).expect("vertex"),
                    end_vertex_id: NonZeroU32::new(start_vertex + (1 - half)),
                });
                let start = f64::from(half) * std::f64::consts::PI;
                curves.push(Curve {
                    parameter_range: IncreasingParameterInterval::new([
                        start,
                        start + std::f64::consts::PI,
                    ]),
                    ..Curve::new(
                        CurveId::compose(&crate::identity::VISIBGEOM_CURVE, next_curve),
                        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                            CircleCurve::try_new(
                                Point3::new(center, 2.0, 0.0),
                                Vector3::new(0.0, 0.0, 1.0),
                                Vector3::new(1.0, 0.0, 0.0),
                                0.5,
                            )
                            .expect("circle"),
                        )),
                    )
                });
                next_curve += 1;
            }
            next_vertex += 2;
            loops.push(crate::test_support::closed_loop(
                NonZeroU32::new(1),
                hole_edges,
            ));
        }
        let map = bindings
            .iter()
            .map(|binding| (binding.half_edge, binding))
            .collect();
        let surface = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        ));
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("context");
        let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
        let groups = partition(
            &ctx,
            &loops.iter().collect::<Vec<_>>(),
            &super::super::FaceBoundary {
                face_id: 1,
                surface: &surface,
                incidence: &map,
                vertices: &vertices,
                native_pcurves: &NativePcurveCandidates::new(),
                chart_paths: &crate::curve::ChartPaths::default(),
                curves: NativeCurveEvidence {
                    model_curves: &curves,
                    curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                        curves.iter().map(|curve| curve.id.as_str()),
                        "creo:visibgeom:curve#",
                    ),
                    source_carriers: &carriers,
                },
            },
        )
        .expect("partition operation");
        if overlap {
            assert!(groups.is_none());
        } else {
            let groups = groups.expect("two disjoint regions");
            assert_eq!(groups.len(), 2);
            assert_eq!(
                groups[0]
                    .iter()
                    .map(|lp| lp.half_edges()[0].curve_id)
                    .collect::<Vec<_>>(),
                [1, 5]
            );
            assert_eq!(
                groups[1]
                    .iter()
                    .map(|lp| lp.half_edges()[0].curve_id)
                    .collect::<Vec<_>>(),
                [7, 11]
            );
        }
    }
}

#[test]
fn only_the_bounded_arc_must_avoid_other_boundary_segments() {
    let arc = CircularArc {
        circle: ([0.0, 0.0], 1.0),
        endpoints: [[1.0, 0.0], [-1.0, 0.0]],
        midpoint: [0.0, 1.0],
        span: std::f64::consts::PI,
    };
    assert!(segment_arc_crosses([0.0, 0.0], [0.0, 2.0], &arc));
    assert!(!segment_arc_crosses([0.0, -2.0], [0.0, -0.5], &arc));
    assert!(!segment_arc_crosses([1.0, 0.0], [2.0, 0.0], &arc));
    let crossing = CircularArc {
        circle: ([0.0, 1.0], 1.0),
        endpoints: [[1.0, 1.0], [-1.0, 1.0]],
        midpoint: [0.0, 0.0],
        span: std::f64::consts::PI,
    };
    assert!(arcs_cross(&arc, &crossing));
    let separate = CircularArc {
        circle: ([5.0, 0.0], 1.0),
        endpoints: [[6.0, 0.0], [4.0, 0.0]],
        midpoint: [5.0, 1.0],
        span: std::f64::consts::PI,
    };
    assert!(!arcs_cross(&arc, &separate));
}

#[test]
fn bounded_arc_must_bulge_outside_and_follow_its_source_interval() {
    let points = [[-1.0, 0.0], [1.0, 0.0], [1.0, -2.0], [-1.0, -2.0]];
    let lp = crate::test_support::closed_loop(
        NonZeroU32::new(1),
        (1..=4)
            .map(|curve_id| HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    );
    let plane = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let mut curves = Vec::new();
    curves.push(Curve {
        parameter_range: IncreasingParameterInterval::new([0.0, std::f64::consts::PI]),
        ..Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, 1),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("circle"),
            )),
        )
    });
    for index in 1..4 {
        let a = Point3::new(points[index][0], points[index][1], 0.0);
        let next = points[(index + 1) % points.len()];
        let b = Point3::new(next[0], next[1], 0.0);
        let direction = b.vector_from(a).unit().expect("direction");
        curves.push(Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, index + 1),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(a, direction).expect("line"),
            )),
        ));
    }
    let world: Vec<_> = (0..points.len())
        .map(|index| {
            [points[index], points[(index + 1) % points.len()]]
                .map(|point| [point[0], point[1], 0.0])
        })
        .collect();
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    for valid in [true, false] {
        if !valid {
            curves[0].parameter_range =
                IncreasingParameterInterval::new([0.0, std::f64::consts::TAU]);
        }
        let evidence = NativeCurveEvidence {
            model_curves: &curves,
            curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                curves.iter().map(|curve| curve.id.as_str()),
                "creo:visibgeom:curve#",
            ),
            source_carriers: &carriers,
        };
        assert_eq!(
            outer_region(&lp, &plane, &points, &world, evidence).is_some(),
            valid
        );
    }
}

/// Whether the one loop through `corners` on a plane is told to cross itself.
/// The side from corner `at` has a line, or else a circle without a range.
fn straight_loop_crosses(corners: &[[f64; 2]], straight: impl Fn(usize) -> bool) -> bool {
    let count = u32::try_from(corners.len()).expect("corners");
    let mut curves = Vec::new();
    let mut vertices = BTreeMap::new();
    let mut bindings = Vec::new();
    let mut half_edges = Vec::new();
    for (at, (index, corner)) in (1_u32..).zip(corners).enumerate() {
        let edge = HalfEdgeId {
            curve_id: index,
            side: crate::topology::Side::Zero,
        };
        half_edges.push(edge);
        vertices.insert(index, [corner[0], corner[1], 0.0]);
        bindings.push(crate::topology::HalfEdgeVertexIncidence {
            half_edge: edge,
            start_vertex_id: NonZeroU32::new(index).expect("vertex"),
            end_vertex_id: NonZeroU32::new(index % count + 1),
        });
        let next = corners[(at + 1) % corners.len()];
        let start = Point3::new(corner[0], corner[1], 0.0);
        let geometry = if straight(at) {
            let direction = Point3::new(next[0], next[1], 0.0)
                .vector_from(start)
                .unit()
                .expect("direction");
            SolvedCurveGeometry::Line(LineCurve::try_new(start, direction).expect("line"))
        } else {
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    corner[0].hypot(corner[1]),
                )
                .expect("circle"),
            )
        };
        curves.push(Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, index),
            CurveGeometry::Solved(geometry),
        ));
    }
    let lp = crate::test_support::closed_loop(NonZeroU32::new(1), half_edges);
    let map = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect();
    let surface = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    straight_loop_crosses_itself(
        &lp,
        &super::super::FaceBoundary {
            face_id: 1,
            surface: &surface,
            incidence: &map,
            vertices: &vertices,
            native_pcurves: &NativePcurveCandidates::new(),
            chart_paths: &crate::curve::ChartPaths::default(),
            curves: NativeCurveEvidence {
                model_curves: &curves,
                curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                    curves.iter().map(|curve| curve.id.as_str()),
                    "creo:visibgeom:curve#",
                ),
                source_carriers: &carriers,
            },
        },
    )
}

#[test]
fn only_a_loop_of_straight_sides_is_told_to_cross_itself() {
    let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 3.0]];
    let bowtie = [[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 3.0]];
    assert!(!straight_loop_crosses(&square, |_| true));
    assert!(straight_loop_crosses(&bowtie, |_| true));
    // A thin C-shaped wall: the chords between the ends of its arcs cross, the
    // arcs do not.
    let on = |radius: f64, degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [radius * cos, radius * sin]
    };
    let wall = [
        on(10.0, 10.0),
        on(10.0, 90.0),
        on(10.0, 350.0),
        on(9.9, 350.0),
        on(9.9, 10.0),
    ];
    assert!(straight_loop_crosses(&wall, |_| true));
    assert!(!straight_loop_crosses(&wall, |at| at == 2 || at == 4));
}

#[test]
fn disjoint_regions_require_simple_boundaries() {
    let concave = [[0.0, 0.0], [3.0, 0.0], [3.0, 3.0], [1.5, 1.0], [0.0, 3.0]];
    let crossed = [[0.0, 0.0], [3.0, 3.0], [0.0, 3.0], [3.0, 0.0]];
    let touching = [[0.0, 0.0], [3.0, 0.0], [3.0, 3.0], [1.5, 0.0], [0.0, 3.0]];
    let reversed_edge = [[0.0, 0.0], [3.0, 0.0], [1.5, 0.0], [3.0, 3.0], [0.0, 3.0]];
    assert!(simple_polygon(&concave));
    assert!(!simple_polygon(&crossed));
    assert!(!simple_polygon(&touching));
    assert!(!simple_polygon(&reversed_edge));
    assert!(crosses_itself(&crossed));
    assert!(!crosses_itself(&touching));
}

#[test]
fn major_arc_outer_cycle_contains_a_hole_outside_its_chord_polygon() {
    fn line_curve(id: u32, start: [f64; 3], end: [f64; 3]) -> Curve {
        let direction = Point3::from(end)
            .vector_from(Point3::from(start))
            .unit()
            .expect("direction");
        Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::from(start), direction).expect("line"),
            )),
        )
    }

    fn circle_curve(
        id: u32,
        center: [f64; 3],
        reference: [f64; 3],
        radius: f64,
        range: [f64; 2],
    ) -> Curve {
        Curve {
            parameter_range: IncreasingParameterInterval::new(range),
            ..Curve::new(
                CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    CircleCurve::try_new(
                        Point3::from(center),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::from(reference),
                        radius,
                    )
                    .expect("circle"),
                )),
            )
        }
    }

    let groups = |hole_center: [f64; 2], hole_radius: f64| {
        let high = 5.0 * 3.0_f64.sqrt();
        let outer_points = [
            [5.0, high, 0.0],
            [5.0, 11.0, 0.0],
            [-5.0, 11.0, 0.0],
            [-5.0, high, 0.0],
        ];
        let mut curves = Vec::new();
        let mut bindings = Vec::new();
        let mut vertices = BTreeMap::new();
        for (index, point) in outer_points.iter().enumerate() {
            let vertex = u32::try_from(index).expect("index") + 1;
            vertices.insert(vertex, *point);
            if index < 3 {
                let id = vertex;
                curves.push(line_curve(id, *point, outer_points[index + 1]));
                bindings.push(crate::topology::HalfEdgeVertexIncidence {
                    half_edge: HalfEdgeId {
                        curve_id: id,
                        side: crate::topology::Side::Zero,
                    },
                    start_vertex_id: NonZeroU32::new(vertex).expect("vertex"),
                    end_vertex_id: NonZeroU32::new(vertex + 1),
                });
            }
        }
        let end = outer_points[3];
        curves.push(circle_curve(
            4,
            [0.0, 0.0, 0.0],
            [end[0] / 10.0, end[1] / 10.0, 0.0],
            10.0,
            [0.0, 5.0 * std::f64::consts::PI / 3.0],
        ));
        bindings.push(crate::topology::HalfEdgeVertexIncidence {
            half_edge: HalfEdgeId {
                curve_id: 4,
                side: crate::topology::Side::Zero,
            },
            start_vertex_id: NonZeroU32::new(4).expect("vertex"),
            end_vertex_id: NonZeroU32::new(1),
        });
        vertices.insert(5, [hole_center[0] + hole_radius, hole_center[1], 0.0]);
        vertices.insert(6, [hole_center[0] - hole_radius, hole_center[1], 0.0]);
        curves.push(circle_curve(
            5,
            [hole_center[0], hole_center[1], 0.0],
            [1.0, 0.0, 0.0],
            hole_radius,
            [0.0, std::f64::consts::PI],
        ));
        curves.push(circle_curve(
            6,
            [hole_center[0], hole_center[1], 0.0],
            [-1.0, 0.0, 0.0],
            hole_radius,
            [0.0, std::f64::consts::PI],
        ));
        for (curve_id, start, end) in [(5, 5, 6), (6, 6, 5)] {
            bindings.push(crate::topology::HalfEdgeVertexIncidence {
                half_edge: HalfEdgeId {
                    curve_id,
                    side: crate::topology::Side::Zero,
                },
                start_vertex_id: NonZeroU32::new(start).expect("vertex"),
                end_vertex_id: NonZeroU32::new(end),
            });
        }
        let half_edge = |curve_id| HalfEdgeId {
            curve_id,
            side: crate::topology::Side::Zero,
        };
        let loops = [
            crate::test_support::closed_loop(NonZeroU32::new(1), (1..=4).map(half_edge).collect()),
            crate::test_support::closed_loop(NonZeroU32::new(1), (5..=6).map(half_edge).collect()),
        ];
        let incidence = bindings
            .iter()
            .map(|binding| (binding.half_edge, binding))
            .collect();
        let surface = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        ));
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("context");
        let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
        let groups = partition(
            &ctx,
            &loops.iter().collect::<Vec<_>>(),
            &super::super::FaceBoundary {
                face_id: 1,
                surface: &surface,
                incidence: &incidence,
                vertices: &vertices,
                native_pcurves: &NativePcurveCandidates::new(),
                chart_paths: &crate::curve::ChartPaths::default(),
                curves: NativeCurveEvidence {
                    model_curves: &curves,
                    curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                        curves.iter().map(|curve| curve.id.as_str()),
                        "creo:visibgeom:curve#",
                    ),
                    source_carriers: &carriers,
                },
            },
        )
        .expect("partition operation");
        groups.map(|groups| {
            groups
                .into_iter()
                .map(|group| {
                    group
                        .into_iter()
                        .map(|lp| lp.half_edges()[0].curve_id)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        })
    };

    assert_eq!(groups([0.0, 0.0], 1.0), Some(vec![vec![1, 5]]));
    assert_eq!(groups([0.0, 12.0], 1.0), None);
    assert_eq!(groups([0.0, 0.0], 10.5), None);
}

#[test]
fn disjoint_arc_regions_use_arc_bounds_not_full_circle_bounds() {
    fn line_curve(id: u32, start: [f64; 3], end: [f64; 3]) -> Curve {
        let direction = Point3::from(end)
            .vector_from(Point3::from(start))
            .unit()
            .expect("direction");
        Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::from(start), direction).expect("line"),
            )),
        )
    }

    fn arc_curve(id: u32, reference: [f64; 3], radius: f64, range: [f64; 2]) -> Curve {
        Curve {
            parameter_range: IncreasingParameterInterval::new(range),
            ..Curve::new(
                CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    CircleCurve::try_new(
                        Point3::new(0.0, 4.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::from(reference),
                        radius,
                    )
                    .expect("circle"),
                )),
            )
        }
    }

    let third = 3.0_f64.sqrt();
    let vertices_by_id = BTreeMap::from([
        (1, [-third, 3.0, 0.0]),
        (2, [third, 3.0, 0.0]),
        (3, [third, 1.0, 0.0]),
        (4, [-third, 1.0, 0.0]),
        (5, [third, 5.0, 0.0]),
        (6, [-third, 5.0, 0.0]),
        (7, [-third, 7.0, 0.0]),
        (8, [third, 7.0, 0.0]),
    ]);
    let span = 2.0 * std::f64::consts::FRAC_PI_3;
    let lower_reference = [-third / 2.0, -0.5, 0.0];
    let upper_reference = [third / 2.0, 0.5, 0.0];
    let curves = vec![
        arc_curve(1, lower_reference, 2.0, [0.0, span]),
        line_curve(2, [third, 3.0, 0.0], [third, 1.0, 0.0]),
        line_curve(3, [third, 1.0, 0.0], [-third, 1.0, 0.0]),
        line_curve(4, [-third, 1.0, 0.0], [-third, 3.0, 0.0]),
        arc_curve(5, upper_reference, 2.0, [0.0, span]),
        line_curve(6, [-third, 5.0, 0.0], [-third, 7.0, 0.0]),
        line_curve(7, [-third, 7.0, 0.0], [third, 7.0, 0.0]),
        line_curve(8, [third, 7.0, 0.0], [third, 5.0, 0.0]),
    ];
    let bindings: Vec<_> = [
        (1, 1, 2),
        (2, 2, 3),
        (3, 3, 4),
        (4, 4, 1),
        (5, 5, 6),
        (6, 6, 7),
        (7, 7, 8),
        (8, 8, 5),
    ]
    .into_iter()
    .map(
        |(curve_id, start, end)| crate::topology::HalfEdgeVertexIncidence {
            half_edge: HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            },
            start_vertex_id: NonZeroU32::new(start).expect("vertex"),
            end_vertex_id: NonZeroU32::new(end),
        },
    )
    .collect();
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect();
    let half_edge = |curve_id| HalfEdgeId {
        curve_id,
        side: crate::topology::Side::Zero,
    };
    let loops = [
        crate::test_support::closed_loop(NonZeroU32::new(1), (1..=4).map(half_edge).collect()),
        crate::test_support::closed_loop(NonZeroU32::new(1), (5..=8).map(half_edge).collect()),
    ];
    let surface = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("context");
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let groups = partition(
        &ctx,
        &loops.iter().collect::<Vec<_>>(),
        &super::super::FaceBoundary {
            face_id: 1,
            surface: &surface,
            incidence: &incidence,
            vertices: &vertices_by_id,
            native_pcurves: &NativePcurveCandidates::new(),
            chart_paths: &crate::curve::ChartPaths::default(),
            curves: NativeCurveEvidence {
                model_curves: &curves,
                curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                    curves.iter().map(|curve| curve.id.as_str()),
                    "creo:visibgeom:curve#",
                ),
                source_carriers: &carriers,
            },
        },
    )
    .expect("partition operation")
    .expect("disjoint outer regions");
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0][0].half_edges()[0].curve_id, 1);
    assert_eq!(groups[1][0].half_edges()[0].curve_id, 5);
}

#[test]
fn nested_same_winding_planar_loop_becomes_its_own_region() {
    let square = |min: f64, max: f64, counter_clockwise: bool| {
        let mut points = vec![[min, min], [max, min], [max, max], [min, max]];
        if !counter_clockwise {
            points.reverse();
        }
        points
    };
    let outer = square(0.0, 10.0, true);
    let hole = square(3.0, 7.0, false);
    let island = square(4.0, 6.0, true);
    let nested = vec![outer.clone(), hole.clone(), island];
    assert!(group_polygons(&nested, PolygonGroupMode::DisjointOnly).is_none());
    assert_eq!(
        group_polygons(&nested, PolygonGroupMode::NestedOnly),
        Some(vec![vec![0, 1], vec![2]])
    );
    assert!(group_polygons(&[outer.clone(), hole], PolygonGroupMode::NestedOnly).is_none());
    assert!(group_polygons(
        &[outer.clone(), square(3.0, 7.0, true)],
        PolygonGroupMode::NestedOnly
    )
    .is_none());
    let touching_hole = vec![[0.0, 0.0], [2.0, 4.0], [4.0, 2.0]];
    assert!(group_polygons(
        &[outer.clone(), touching_hole.clone()],
        PolygonGroupMode::DisjointOnly
    )
    .is_none());
    assert!(group_polygons(
        &[outer.clone(), touching_hole],
        PolygonGroupMode::NestedOnly
    )
    .is_none());
    let disjoint = vec![outer.clone(), square(20.0, 30.0, true)];
    assert_eq!(
        group_polygons(&disjoint, PolygonGroupMode::DisjointOnly),
        Some(vec![vec![0], vec![1]])
    );
    assert!(group_polygons(&disjoint, PolygonGroupMode::NestedOnly).is_none());
    let touching = vec![outer, square(10.0, 20.0, true)];
    assert_eq!(
        group_polygons(&touching, PolygonGroupMode::DisjointOnly),
        Some(vec![vec![0], vec![1]])
    );
    assert!(group_polygons(&touching, PolygonGroupMode::NestedOnly).is_none());
}

#[test]
fn group_polygons_keeps_polygons_that_share_sides_and_rejects_identical_ones() {
    let bottom = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [1.0, 2.0], [0.0, 2.0]];
    let top = vec![[0.0, 2.0], [1.0, 2.0], [4.0, 2.0], [4.0, 4.0], [0.0, 4.0]];
    // Two disjoint polygons sharing exact boundary segments along v = 2.0.
    let top_single_edge = vec![[0.0, 2.0], [1.0, 2.0], [1.5, 3.0], [4.0, 4.0], [0.0, 4.0]];
    assert_eq!(
        group_polygons(
            &[bottom.clone(), top_single_edge],
            PolygonGroupMode::DisjointOnly
        ),
        Some(vec![vec![0], vec![1]])
    );
    assert_eq!(
        group_polygons(&[bottom.clone(), top], PolygonGroupMode::DisjointOnly),
        Some(vec![vec![0], vec![1]])
    );
    // Identical polygons share every edge and must remain rejected.
    assert!(group_polygons(&[bottom.clone(), bottom], PolygonGroupMode::DisjointOnly).is_none());
    // A side that only part of another side lies on is a touch.
    let left = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 2.0]];
    let right_partial = vec![[1.0, 2.0], [5.0, 2.0], [5.0, 4.0], [1.0, 4.0]];
    assert_eq!(
        group_polygons(&[left, right_partial], PolygonGroupMode::DisjointOnly),
        Some(vec![vec![0], vec![1]])
    );
    // Nested polygon flush with one outer edge must stay rejected in DisjointOnly.
    let flush_hole = vec![[1.0, 0.0], [3.0, 0.0], [3.0, 1.0], [1.0, 1.0]];
    let outer = vec![
        [0.0, 0.0],
        [1.0, 0.0],
        [3.0, 0.0],
        [4.0, 0.0],
        [4.0, 4.0],
        [0.0, 4.0],
    ];
    assert!(group_polygons(&[outer, flush_hole], PolygonGroupMode::DisjointOnly).is_none());
}

#[test]
fn group_parameter_polygons_splits_disjoint_outer_regions_with_holes() {
    let rect = |u0: f64, u1: f64, v0: f64, v1: f64, ccw: bool| {
        let mut pts = vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        if !ccw {
            pts.reverse();
        }
        pts
    };
    let band_a = rect(0.0, 3.0, 0.0, 2.0, true);
    let band_b = rect(0.0, 3.0, 5.0, 10.0, true);
    let hole_1 = rect(0.5, 1.2, 6.0, 9.0, false);
    let hole_2 = rect(1.8, 2.5, 6.0, 9.0, false);
    assert_eq!(
        group_polygons(
            &[
                band_a.clone(),
                band_b.clone(),
                hole_1.clone(),
                hole_2.clone()
            ],
            PolygonGroupMode::MultiRegion
        ),
        Some(vec![vec![0], vec![1, 2, 3]])
    );
    assert!(group_polygons(&[band_b, hole_1], PolygonGroupMode::MultiRegion).is_none());
}

#[test]
fn partition_circle_regions_splits_disjoint_and_nested_annuli() {
    let make_loop = |first: u32, second: u32| {
        crate::test_support::closed_loop(
            NonZeroU32::new(1),
            vec![
                crate::topology::HalfEdgeId {
                    curve_id: first,
                    side: crate::topology::Side::Zero,
                },
                crate::topology::HalfEdgeId {
                    curve_id: second,
                    side: crate::topology::Side::Zero,
                },
            ],
        )
    };
    let loops = [
        make_loop(10, 11),
        make_loop(20, 21),
        make_loop(30, 31),
        make_loop(40, 41),
    ];
    let disjoint_annuli = [
        (&loops[0], ([0.0, 0.0], 10.0)),
        (&loops[1], ([0.0, 0.0], 4.0)),
        (&loops[2], ([30.0, 0.0], 10.0)),
        (&loops[3], ([30.0, 0.0], 4.0)),
    ];
    let groups = super::partition_circle_regions(&disjoint_annuli).expect("two disjoint annuli");
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].len(), 2);
    assert_eq!(groups[0][0].half_edges()[0].curve_id, 10);
    assert_eq!(groups[0][1].half_edges()[0].curve_id, 20);
    assert_eq!(groups[1].len(), 2);
    assert_eq!(groups[1][0].half_edges()[0].curve_id, 30);
    assert_eq!(groups[1][1].half_edges()[0].curve_id, 40);

    assert!(super::partition_circle_regions(&disjoint_annuli[..2]).is_none());
    let overlapping = [
        (&loops[0], ([0.0, 0.0], 10.0)),
        (&loops[1], ([15.0, 0.0], 10.0)),
    ];
    assert!(super::partition_circle_regions(&overlapping).is_none());
}

#[test]
fn concentric_non_overlapping_arcs_and_tangent_shared_endpoints_do_not_cross() {
    let first = CircularArc {
        circle: ([0.0, 0.0], 2.0),
        endpoints: [[2.0, 0.0], [0.0, 2.0]],
        midpoint: [2.0_f64.sqrt(), 2.0_f64.sqrt()],
        span: std::f64::consts::FRAC_PI_2,
    };
    let adjacent = CircularArc {
        circle: ([0.0, 0.0], 2.0),
        endpoints: [[0.0, 2.0], [-2.0, 0.0]],
        midpoint: [-2.0_f64.sqrt(), 2.0_f64.sqrt()],
        span: std::f64::consts::FRAC_PI_2,
    };
    let overlapping = CircularArc {
        circle: ([0.0, 0.0], 2.0),
        endpoints: [
            [
                2.0 * (0.25 * std::f64::consts::PI).cos(),
                2.0 * (0.25 * std::f64::consts::PI).sin(),
            ],
            [-2.0, 0.0],
        ],
        midpoint: [0.0, 2.0],
        span: 0.75 * std::f64::consts::PI,
    };
    assert!(!arcs_cross(&first, &adjacent));
    assert!(arcs_cross(&first, &overlapping));

    // A line tangent at a shared arc endpoint with tiny rounding does not cross;
    // a secant penetrating the circle interior does cross.
    assert!(!segment_arc_crosses(
        [2.0 - 1.0e-12, -2.0],
        [2.0, 0.0],
        &first
    ));
    assert!(segment_arc_crosses([1.0, -2.0], [1.0, 3.0], &first));
}

#[test]
fn group_polygons_keeps_nested_loops_far_from_origin() {
    let square = |inset: f64, counterclockwise: bool| {
        let (low, high) = (3.0e8 + 0.3 + inset, 3.0e8 + 10.3 - inset);
        let mut corners = vec![[low, low], [high, low], [high, high], [low, high]];
        if !counterclockwise {
            corners.reverse();
        }
        corners
    };
    assert_eq!(
        group_polygons(
            &[square(0.0, true), square(2.0, false), square(4.0, true)],
            PolygonGroupMode::NestedOnly
        ),
        Some(vec![vec![0, 1], vec![2]])
    );
}

#[test]
fn only_polygons_with_finite_boxes_beyond_every_tolerance_are_apart() {
    let square = |left: f64| {
        let right = left + 1.0;
        vec![[left, 0.0], [right, 0.0], [right, 1.0], [left, 1.0]]
    };
    let extent = |polygon: &[[f64; 2]]| PolygonExtent::of(polygon);
    let first = extent(&square(0.0)).expect("finite square");
    // The largest coordinate of both squares is 2.
    let gap = 2.0 * 2.0 * EPS_REGION;
    for (left, apart) in [
        (1.0, false),
        (1.0 + 0.9 * gap, false),
        (1.0 + 1.1 * gap, true),
    ] {
        let second = extent(&square(left)).expect("finite square");
        assert_eq!(first.is_apart_from(&second), apart, "{left}");
        assert_eq!(second.is_apart_from(&first), apart, "{left}");
    }
    assert!(extent(&[]).is_none());
    assert!(extent(&[[0.0, 0.0], [f64::NAN, 0.0], [1.0, 1.0]]).is_none());
    assert_eq!(
        group_polygons(&[square(0.0), square(5.0)], PolygonGroupMode::MultiRegion),
        Some(vec![vec![0], vec![1]])
    );
}

#[test]
fn segment_arc_crosses_treats_both_sides_of_tangent_as_touch() {
    let half_arc = CircularArc {
        circle: ([0.0, 0.0], 1.0),
        endpoints: [[1.0, 0.0], [-1.0, 0.0]],
        midpoint: [0.0, 1.0],
        span: std::f64::consts::PI,
    };
    let quarter_arc = CircularArc {
        circle: ([0.0, 0.0], 1.0),
        endpoints: [[1.0, 0.0], [0.0, 1.0]],
        midpoint: [
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        ],
        span: std::f64::consts::FRAC_PI_2,
    };
    for y in [1.0 + 1.0e-12, 1.0 - 1.0e-12] {
        assert!(
            segment_arc_crosses([-2.0, y], [2.0, y], &half_arc),
            "expected touch crossing at y={y}"
        );
        assert!(
            !segment_arc_crosses([-2.0, y], [2.0, y], &quarter_arc),
            "expected tangent at shared endpoint to be ignored at y={y}"
        );
    }
}
