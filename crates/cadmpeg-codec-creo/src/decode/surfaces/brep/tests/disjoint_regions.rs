// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{Curve, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::{
    disjoint_native_parameter_regions, NativeCurveEvidence, NativePcurveCandidates,
};
use super::{cylinder_boundaries, side_zero_loop, CylinderBoundaries};

fn disjoint_native_parameter_regions_service<'a>(
    loops: &[&'a crate::topology::Loop],
    face_id: u32,
    surface: &SurfaceGeometry,
    incidence: &BTreeMap<crate::topology::HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    native_pcurves: &NativePcurveCandidates,
    curve_evidence: NativeCurveEvidence<'_>,
) -> Option<Vec<Vec<&'a crate::topology::Loop>>> {
    crate::decode::with_service_context(|ctx| {
        disjoint_native_parameter_regions(
            ctx,
            loops,
            &super::super::FaceBoundary {
                face_id,
                surface,
                incidence,
                vertices: solved_vertices,
                native_pcurves,
                chart_paths: &crate::curve::ChartPaths::default(),
                curves: curve_evidence,
            },
        )
    })
    .expect("split the disjoint native parameter regions")
}

#[test]
fn native_parameter_regions_split_disjoint_cylindrical_loops_only() {
    let turn = std::f64::consts::TAU;
    let cases = [
        (
            [
                [turn - 0.8, 0.0],
                [turn + 0.8, 0.0],
                [turn + 0.8, 4.0],
                [turn - 0.8, 4.0],
            ],
            [[0.2, 1.0], [0.2, 3.0], [0.4, 3.0], [0.4, 1.0]],
            None,
        ),
        (
            [
                [turn - 0.8, 0.0],
                [turn + 0.8, 0.0],
                [turn + 0.8, 1.0],
                [turn - 0.8, 1.0],
            ],
            [[1.0, 0.0], [1.5, 0.0], [1.5, 1.0], [1.0, 1.0]],
            Some(2),
        ),
        (
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            [[0.0, 3.0], [1.0, 3.0], [1.0, 4.0], [0.0, 4.0]],
            Some(2),
        ),
        (
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            [[0.5, 0.5], [1.5, 0.5], [1.5, 1.5], [0.5, 1.5]],
            None,
        ),
        (
            [[0.0, 0.0], [1.0, 0.0], [1.0, 4.0], [0.0, 4.0]],
            [[0.25, 1.0], [0.75, 1.0], [0.75, 3.0], [0.25, 3.0]],
            None,
        ),
    ];
    for (first_polygon, second_polygon, expected) in cases {
        let first = side_zero_loop(10..14);
        let second = side_zero_loop(20..24);
        let CylinderBoundaries {
            surface,
            bindings,
            solved_vertices,
            native_pcurves,
        } = cylinder_boundaries([&first, &second], [first_polygon, second_polygon]);
        let incidence = bindings
            .iter()
            .map(|binding| (binding.half_edge, binding))
            .collect::<BTreeMap<_, _>>();
        let curve_positions = crate::uniqueness::NumberedIdentityPositions::new(
            std::iter::empty::<&str>(),
            "creo:visibgeom:curve#",
        );
        let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
        let curve_evidence = NativeCurveEvidence {
            model_curves: &[],
            curve_positions: &curve_positions,
            source_carriers: &source_carriers,
        };
        let regions = disjoint_native_parameter_regions_service(
            &[&first, &second],
            5,
            &surface,
            &incidence,
            &solved_vertices,
            &native_pcurves,
            curve_evidence,
        );
        assert_eq!(regions.map(|groups| groups.len()), expected);
    }
}

#[test]
fn disjoint_cylinder_regions_sample_solved_curves_across_the_seam() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::topology::IncreasingParameterInterval;
    use std::num::NonZeroU32;

    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let line = |id: u32, start: [f64; 3], end: [f64; 3]| {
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
    };
    let arc =
        |id: u32, center: [f64; 3], axis: [f64; 3], reference: [f64; 3], range: [f64; 2]| Curve {
            parameter_range: IncreasingParameterInterval::new(range),
            ..Curve::new(
                CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    CircleCurve::try_new(
                        Point3::from(center),
                        Vector3::from(axis),
                        Vector3::from(reference),
                        2.0,
                    )
                    .expect("circle"),
                )),
            )
        };
    let pi = std::f64::consts::PI;
    let curves = vec![
        arc(
            10,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, pi],
        ),
        line(11, [-2.0, 0.0, 0.0], [-2.0, 0.0, 1.0]),
        arc(
            12,
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [-1.0, 0.0, 0.0],
            [0.0, pi],
        ),
        line(13, [2.0, 0.0, 1.0], [2.0, 0.0, 0.0]),
        arc(
            20,
            [0.0, 0.0, 3.0],
            [0.0, 0.0, 1.0],
            [-1.0, 0.0, 0.0],
            [0.0, pi],
        ),
        line(21, [2.0, 0.0, 3.0], [2.0, 0.0, 4.0]),
        arc(
            22,
            [0.0, 0.0, 4.0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            [0.0, pi],
        ),
        line(23, [-2.0, 0.0, 4.0], [-2.0, 0.0, 3.0]),
    ];
    let vertices = BTreeMap::from([
        (1, [2.0, 0.0, 0.0]),
        (2, [-2.0, 0.0, 0.0]),
        (3, [-2.0, 0.0, 1.0]),
        (4, [2.0, 0.0, 1.0]),
        (5, [-2.0, 0.0, 3.0]),
        (6, [2.0, 0.0, 3.0]),
        (7, [2.0, 0.0, 4.0]),
        (8, [-2.0, 0.0, 4.0]),
    ]);
    let bindings: Vec<_> = [
        (10, 1, 2),
        (11, 2, 3),
        (12, 3, 4),
        (13, 4, 1),
        (20, 5, 6),
        (21, 6, 7),
        (22, 7, 8),
        (23, 8, 5),
    ]
    .into_iter()
    .map(
        |(curve_id, start, end)| crate::topology::HalfEdgeVertexIncidence {
            half_edge: crate::topology::HalfEdgeId {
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
        .collect::<BTreeMap<_, _>>();
    let half_edge = |curve_id| crate::topology::HalfEdgeId {
        curve_id,
        side: crate::topology::Side::Zero,
    };
    let first = crate::test_support::closed_loop(
        NonZeroU32::new(5),
        [10, 11, 12, 13].into_iter().map(half_edge).collect(),
    );
    let second = crate::test_support::closed_loop(
        NonZeroU32::new(5),
        [20, 21, 22, 23].into_iter().map(half_edge).collect(),
    );
    let curve_positions = crate::uniqueness::NumberedIdentityPositions::new(
        curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let curve_evidence = NativeCurveEvidence {
        model_curves: &curves,
        curve_positions: &curve_positions,
        source_carriers: &source_carriers,
    };
    let regions = disjoint_native_parameter_regions_service(
        &[&first, &second],
        5,
        &surface,
        &incidence,
        &vertices,
        &NativePcurveCandidates::new(),
        curve_evidence,
    )
    .expect("separate the disconnected cylinder regions across the seam");
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0][0].half_edges()[0].curve_id, 10);
    assert_eq!(regions[1][0].half_edges()[0].curve_id, 20);
}

#[test]
fn disjoint_planar_loop_regions_follow_stored_two_chart_samples() {
    use crate::curve::TwoChartPcurveSamples;
    use cadmpeg_ir::geometry::{analytic::PlaneSurface, SolvedSurfaceGeometry};

    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
    ));
    let make_loop = |first_curve: u32, first_vertex: u32, points: &[[f64; 2]]| {
        let mut bindings = Vec::new();
        let count = u32::try_from(points.len()).expect("small polygon");
        for index in 0..count {
            let curve_id = first_curve + index;
            bindings.push(crate::topology::HalfEdgeVertexIncidence {
                half_edge: crate::topology::HalfEdgeId {
                    curve_id,
                    side: crate::topology::Side::Zero,
                },
                start_vertex_id: std::num::NonZeroU32::new(first_vertex + index).expect("vertex"),
                end_vertex_id: std::num::NonZeroU32::new(first_vertex + (index + 1) % count),
            });
        }
        let lp = crate::test_support::closed_loop(
            std::num::NonZeroU32::new(5),
            bindings.iter().map(|binding| binding.half_edge).collect(),
        );
        let vertices = points
            .iter()
            .enumerate()
            .map(|(index, point)| {
                (
                    first_vertex + u32::try_from(index).expect("index"),
                    [point[0], point[1], 0.0],
                )
            })
            .collect::<Vec<_>>();
        (lp, vertices, bindings)
    };
    let (first, first_vertices, first_bindings) =
        make_loop(10, 1, &[[-3.0, 0.0], [3.0, 0.0], [0.0, 4.0]]);
    let (second, second_vertices, second_bindings) = make_loop(
        20,
        11,
        &[[-2.0, -2.0], [2.0, -2.0], [2.0, 0.5], [-2.0, 0.5]],
    );
    let mut vertices = BTreeMap::new();
    vertices.extend(first_vertices);
    vertices.extend(second_vertices);
    let mut bindings = first_bindings;
    bindings.extend(second_bindings);
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let chord_samples = vec![
        [-3.0, 0.0],
        [-2.4, 0.7],
        [-1.5, 1.2],
        [-0.5, 1.6],
        [0.5, 1.6],
        [1.5, 1.2],
        [2.4, 0.7],
        [3.0, 0.0],
    ];
    let make_record = |samples: Vec<[f64; 2]>| TwoChartPcurveSamples {
        curve_id: 10,
        faces: [5, 6],
        samples: samples.into_iter().map(|uv| [uv, [0.0, 0.0]]).collect(),
        offset: 0,
    };
    let loops = [&first, &second];
    let boundary = super::super::FaceBoundary {
        face_id: 5,
        surface: &surface,
        incidence: &incidence,
        vertices: &vertices,
        native_pcurves: &NativePcurveCandidates::new(),
        chart_paths: &crate::curve::ChartPaths::default(),
        curves: NativeCurveEvidence {
            model_curves: &[],
            curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                std::iter::empty::<&str>(),
                "creo:visibgeom:curve#",
            ),
            source_carriers: &crate::decode::source_carriers::SourceUnitCarriers::default(),
        },
    };
    let regions = |boundary: super::super::FaceBoundary<'_>| {
        crate::decode::with_service_context(|ctx| {
            super::super::regions::planar_regions(
                ctx,
                &loops,
                &boundary,
                super::super::regions::PolygonGroupMode::DisjointOnly,
            )
        })
        .expect("region operation")
    };
    assert!(regions(super::super::FaceBoundary {
        chart_paths: &crate::curve::ChartPaths::default(),
        ..boundary
    })
    .is_none());
    for samples in [
        chord_samples.clone(),
        chord_samples.into_iter().rev().collect(),
    ] {
        let groups = regions(super::super::FaceBoundary {
            chart_paths: &crate::curve::ChartPaths::new(&[make_record(samples)]),
            ..boundary
        })
        .expect("sampled curved loop separates from the lower loop");
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0][0].half_edges()[0].curve_id, 10);
        assert_eq!(groups[1][0].half_edges()[0].curve_id, 20);
    }
}

#[test]
fn periodic_cylinder_regions_compare_unwrapped_u_bounds_modulo_one_turn() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::topology::IncreasingParameterInterval;
    use std::num::NonZeroU32;

    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let tau = std::f64::consts::TAU;
    let point = |angle: f64, z: f64| [2.0 * angle.cos(), 2.0 * angle.sin(), z];
    let arc = |id: u32, z: f64, range: [f64; 2]| Curve {
        parameter_range: IncreasingParameterInterval::new(range),
        ..Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0,
                )
                .expect("circle"),
            )),
        )
    };
    let line = |id: u32, start: [f64; 3], end: [f64; 3]| {
        let direction = Vector3::new(end[0] - start[0], end[1] - start[1], end[2] - start[2])
            .unit()
            .expect("direction");
        Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::from(start), direction).expect("line"),
            )),
        )
    };
    let seam_start = 6.2_f64;
    let seam_end = 0.1_f64 + tau;
    let first_vertices = [
        point(seam_start, 0.0),
        point(seam_end, 0.0),
        point(seam_end, 1.0),
        point(seam_start, 1.0),
    ];
    let second_vertices = [
        point(0.05, 0.5),
        point(0.25, 0.5),
        point(0.25, 1.5),
        point(0.05, 1.5),
    ];
    let curves = vec![
        arc(10, 0.0, [seam_start, seam_end]),
        line(11, first_vertices[1], first_vertices[2]),
        arc(12, 1.0, [seam_start, seam_end]),
        line(13, first_vertices[3], first_vertices[0]),
        arc(20, 0.5, [0.05, 0.25]),
        line(21, second_vertices[1], second_vertices[2]),
        arc(22, 1.5, [0.05, 0.25]),
        line(23, second_vertices[3], second_vertices[0]),
    ];
    let mut vertices = BTreeMap::new();
    for (index, point) in first_vertices.into_iter().enumerate() {
        vertices.insert(u32::try_from(index + 1).expect("vertex"), point);
    }
    for (index, point) in second_vertices.into_iter().enumerate() {
        vertices.insert(u32::try_from(index + 5).expect("vertex"), point);
    }
    let bindings: Vec<_> = [
        (10, 1, 2),
        (11, 2, 3),
        (12, 3, 4),
        (13, 4, 1),
        (20, 5, 6),
        (21, 6, 7),
        (22, 7, 8),
        (23, 8, 5),
    ]
    .into_iter()
    .map(
        |(curve_id, start, end)| crate::topology::HalfEdgeVertexIncidence {
            half_edge: crate::topology::HalfEdgeId {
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
        .collect::<BTreeMap<_, _>>();
    let half_edge = |curve_id| crate::topology::HalfEdgeId {
        curve_id,
        side: crate::topology::Side::Zero,
    };
    let first = crate::test_support::closed_loop(
        NonZeroU32::new(5),
        [10, 11, 12, 13].into_iter().map(half_edge).collect(),
    );
    let second = crate::test_support::closed_loop(
        NonZeroU32::new(5),
        [20, 21, 22, 23].into_iter().map(half_edge).collect(),
    );
    let curve_positions = crate::uniqueness::NumberedIdentityPositions::new(
        curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let curve_evidence = NativeCurveEvidence {
        model_curves: &curves,
        curve_positions: &curve_positions,
        source_carriers: &source_carriers,
    };
    let regions = disjoint_native_parameter_regions_service(
        &[&first, &second],
        5,
        &surface,
        &incidence,
        &vertices,
        &NativePcurveCandidates::new(),
        curve_evidence,
    );
    assert!(regions.is_none());
}

#[test]
fn disjoint_regions_expand_two_edge_nonlinear_loop_and_reject_overlap_or_slit() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::topology::IncreasingParameterInterval;
    use std::num::NonZeroU32;

    let half_edge = |curve_id| crate::topology::HalfEdgeId {
        curve_id,
        side: crate::topology::Side::Zero,
    };
    let plane = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let plane_line = |id: u32, a: [f64; 3], b: [f64; 3]| {
        let dir = Point3::from(b)
            .vector_from(Point3::from(a))
            .unit()
            .expect("dir");
        Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::from(a), dir).expect("line"),
            )),
        )
    };
    let plane_arc = |id: u32, center: [f64; 3], radius: f64, range: [f64; 2]| Curve {
        parameter_range: IncreasingParameterInterval::new(range),
        ..Curve::new(
            CurveId::compose(&crate::identity::VISIBGEOM_CURVE, id),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::from(center),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )
                .expect("circle"),
            )),
        )
    };
    let sqrt3 = 3.0_f64.sqrt();
    let p_lo = [5.0, -sqrt3, 0.0];
    let p_hi = [5.0, sqrt3, 0.0];
    let a_min = (-sqrt3).atan2(1.0);
    let a_max = sqrt3.atan2(1.0);
    let b_min = sqrt3.atan2(-1.0);
    let b_max = b_min + 2.0 * a_max;
    let rect_pts = [
        [0.0, -2.0, 0.0],
        [3.0, -2.0, 0.0],
        [3.0, 2.0, 0.0],
        [0.0, 2.0, 0.0],
    ];
    let mut curves = vec![
        plane_line(10, rect_pts[0], rect_pts[1]),
        plane_line(11, rect_pts[1], rect_pts[2]),
        plane_line(12, rect_pts[2], rect_pts[3]),
        plane_line(13, rect_pts[3], rect_pts[0]),
        // 2-edge lens formed by two intersecting circles of radius 2.0 centered at (4,0) and (6,0).
        plane_arc(20, [4.0, 0.0, 0.0], 2.0, [a_min, a_max]),
        plane_arc(21, [6.0, 0.0, 0.0], 2.0, [b_min, b_max]),
    ];
    let vertices = BTreeMap::from([
        (1, rect_pts[0]),
        (2, rect_pts[1]),
        (3, rect_pts[2]),
        (4, rect_pts[3]),
        (5, p_lo),
        (6, p_hi),
    ]);
    let bindings: Vec<_> = [
        (10, 1, 2),
        (11, 2, 3),
        (12, 3, 4),
        (13, 4, 1),
        (20, 5, 6),
        (21, 6, 5),
    ]
    .into_iter()
    .map(
        |(curve_id, start, end)| crate::topology::HalfEdgeVertexIncidence {
            half_edge: half_edge(curve_id),
            start_vertex_id: NonZeroU32::new(start).expect("vertex"),
            end_vertex_id: NonZeroU32::new(end),
        },
    )
    .collect();
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let first = crate::test_support::closed_loop(
        NonZeroU32::new(5),
        [10, 11, 12, 13].into_iter().map(half_edge).collect(),
    );
    let second = crate::test_support::closed_loop(
        NonZeroU32::new(5),
        [20, 21].into_iter().map(half_edge).collect(),
    );
    let mut native_pcurves = NativePcurveCandidates::new();
    for (curve_id, endpoints) in [
        (10, [[0.0, -2.0], [3.0, -2.0]]),
        (11, [[3.0, -2.0], [3.0, 2.0]]),
        (12, [[3.0, 2.0], [0.0, 2.0]]),
        (13, [[0.0, 2.0], [0.0, -2.0]]),
        (20, [[5.0, -sqrt3], [5.0, sqrt3]]),
        (21, [[5.0, sqrt3], [5.0, -sqrt3]]),
    ] {
        native_pcurves.insert((curve_id, 5), vec![(endpoints, 0)]);
    }
    let curve_positions = crate::uniqueness::NumberedIdentityPositions::new(
        curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let regions = disjoint_native_parameter_regions_service(
        &[&first, &second],
        5,
        &plane,
        &incidence,
        &vertices,
        &native_pcurves,
        NativeCurveEvidence {
            model_curves: &curves,
            curve_positions: &curve_positions,
            source_carriers: &source_carriers,
        },
    );
    assert_eq!(regions.map(|groups| groups.len()), Some(2));

    // Negative case: a rectangle overlapping the lens must fail closed.
    let mut overlap_vertices = vertices.clone();
    overlap_vertices.insert(2, [4.5, -2.0, 0.0]);
    overlap_vertices.insert(3, [4.5, 2.0, 0.0]);
    let mut overlap_curves = curves.clone();
    overlap_curves[0] = plane_line(10, rect_pts[0], [4.5, -2.0, 0.0]);
    overlap_curves[1] = plane_line(11, [4.5, -2.0, 0.0], [4.5, 2.0, 0.0]);
    overlap_curves[2] = plane_line(12, [4.5, 2.0, 0.0], rect_pts[3]);
    let mut overlap_pcurves = native_pcurves.clone();
    overlap_pcurves.insert((10, 5), vec![([[0.0, -2.0], [4.5, -2.0]], 0)]);
    overlap_pcurves.insert((11, 5), vec![([[4.5, -2.0], [4.5, 2.0]], 0)]);
    overlap_pcurves.insert((12, 5), vec![([[4.5, 2.0], [0.0, 2.0]], 0)]);
    let overlapping = disjoint_native_parameter_regions_service(
        &[&first, &second],
        5,
        &plane,
        &incidence,
        &overlap_vertices,
        &overlap_pcurves,
        NativeCurveEvidence {
            model_curves: &overlap_curves,
            curve_positions: &curve_positions,
            source_carriers: &source_carriers,
        },
    );
    assert!(overlapping.is_none());

    // Negative case: replacing the lens with two collinear lines (slit) must fail closed.
    curves[4] = plane_line(20, p_lo, p_hi);
    curves[5] = plane_line(21, p_hi, p_lo);
    let slit = disjoint_native_parameter_regions_service(
        &[&first, &second],
        5,
        &plane,
        &incidence,
        &vertices,
        &native_pcurves,
        NativeCurveEvidence {
            model_curves: &curves,
            curve_positions: &curve_positions,
            source_carriers: &source_carriers,
        },
    );
    assert!(slit.is_none());
}
