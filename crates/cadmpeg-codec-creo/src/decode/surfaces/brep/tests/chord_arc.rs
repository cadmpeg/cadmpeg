// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::{NativeCurveEvidence, NativePcurveCandidates};
use super::{native_parameter_loop_polygon_service, ordered_native_parameter_face_loops_service};

#[test]
fn native_parameter_loops_admit_circle_arc_and_line_chord() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let lp = crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        [10_u32, 11]
            .into_iter()
            .map(|curve_id| crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    );
    let bindings = [(10, 1, 2), (11, 2, 1)]
        .into_iter()
        .map(|(curve_id, start_vertex_id, end_vertex_id)| {
            crate::topology::HalfEdgeVertexIncidence {
                half_edge: crate::topology::HalfEdgeId {
                    curve_id,
                    side: crate::topology::Side::Zero,
                },
                start_vertex_id: std::num::NonZeroU32::new(start_vertex_id)
                    .expect("one-based vertex fixture"),
                end_vertex_id: std::num::NonZeroU32::new(end_vertex_id),
            }
        })
        .collect::<Vec<_>>();
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let solved_vertices = BTreeMap::from([(1, [2.0, 0.0, 0.0]), (2, [0.0, 2.0, 0.0])]);
    let native_pcurves = BTreeMap::from([
        ((10, 5), vec![([[2.0, 0.0], [0.0, 2.0]], 0)]),
        ((11, 5), vec![([[0.0, 2.0], [2.0, 0.0]], 0)]),
    ]);
    let circle = Curve {
        parameter_range: Some(
            cadmpeg_ir::topology::IncreasingParameterInterval::new([
                0.0,
                std::f64::consts::FRAC_PI_2,
            ])
            .expect("quarter turn"),
        ),
        id: CurveId::mint("creo:visibgeom:curve#10".to_owned()).expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("valid CircleCurve fixture"),
        )),
        source_object: None,
    };
    let line = Curve {
        parameter_range: None,
        id: CurveId::mint("creo:visibgeom:curve#11".to_owned()).expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.0, 0.0, 0.0),
                Vector3::new(
                    -std::f64::consts::FRAC_1_SQRT_2,
                    std::f64::consts::FRAC_1_SQRT_2,
                    0.0,
                ),
            )
            .expect("valid LineCurve fixture"),
        )),
        source_object: None,
    };
    let model_curves = vec![circle.clone(), line];
    let typed_nonlinear_curve_ids = BTreeSet::from([10]);
    let curve_positions = crate::decode::uniqueness::NumberedIdentityPositions::new(
        model_curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let evidence = NativeCurveEvidence {
        typed_nonlinear_curve_ids: &typed_nonlinear_curve_ids,
        model_curves: &model_curves,
        curve_positions: &curve_positions,
        source_carriers: &source_carriers,
    };
    let polygon = native_parameter_loop_polygon_service(
        &lp,
        5,
        &surface,
        &incidence,
        &solved_vertices,
        &native_pcurves,
        evidence,
    )
    .expect("bounded circle arc and line chord prove the planar segment");
    assert!(polygon.len() > 2);
    assert_eq!(polygon[0], [2.0, 0.0]);
    assert_eq!(*polygon.last().expect("chord vertex"), [0.0, 2.0]);
    assert!(polygon.iter().any(|point| {
        (point[0] - std::f64::consts::SQRT_2).abs() < 0.25
            && (point[1] - std::f64::consts::SQRT_2).abs() < 0.25
    }));
    assert!(native_parameter_loop_polygon_service(
        &lp,
        5,
        &surface,
        &incidence,
        &solved_vertices,
        &NativePcurveCandidates::new(),
        evidence,
    )
    .is_some());

    let wrong_line = Curve {
        parameter_range: None,
        id: CurveId::mint("creo:visibgeom:curve#11".to_owned()).expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid LineCurve fixture"),
        )),
        source_object: None,
    };
    let wrong_curves = vec![circle, wrong_line];
    let wrong_positions = crate::decode::uniqueness::NumberedIdentityPositions::new(
        wrong_curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    assert!(native_parameter_loop_polygon_service(
        &lp,
        5,
        &surface,
        &incidence,
        &solved_vertices,
        &native_pcurves,
        NativeCurveEvidence {
            typed_nonlinear_curve_ids: &typed_nonlinear_curve_ids,
            model_curves: &wrong_curves,
            curve_positions: &wrong_positions,
            source_carriers: &source_carriers,
        },
    )
    .is_none());
}

#[test]
fn native_parameter_loops_order_a_circle_arc_segment_with_a_polygon() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let make_loop = |curve_ids: &[u32]| {
        crate::test_support::closed_loop(
            std::num::NonZeroU32::new(5),
            curve_ids
                .iter()
                .map(|curve_id| crate::topology::HalfEdgeId {
                    curve_id: *curve_id,
                    side: crate::topology::Side::Zero,
                })
                .collect(),
        )
    };
    let segment_loop = make_loop(&[10, 11]);
    let square_loop = make_loop(&[20, 21, 22, 23]);
    let segment_bindings = [(10, 1, 2), (11, 2, 1)];
    let square_bindings = [(20, 3, 4), (21, 4, 5), (22, 5, 6), (23, 6, 3)];
    let bindings = segment_bindings
        .into_iter()
        .chain(square_bindings)
        .map(|(curve_id, start_vertex_id, end_vertex_id)| {
            crate::topology::HalfEdgeVertexIncidence {
                half_edge: crate::topology::HalfEdgeId {
                    curve_id,
                    side: crate::topology::Side::Zero,
                },
                start_vertex_id: std::num::NonZeroU32::new(start_vertex_id)
                    .expect("one-based vertex fixture"),
                end_vertex_id: std::num::NonZeroU32::new(end_vertex_id),
            }
        })
        .collect::<Vec<_>>();
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let square_points = [[-3.0, -3.0], [3.0, -3.0], [3.0, 3.0], [-3.0, 3.0]];
    let mut solved_vertices = BTreeMap::from([(1, [2.0, 0.0, 0.0]), (2, [0.0, 2.0, 0.0])]);
    let mut native_pcurves = NativePcurveCandidates::from([
        ((10, 5), vec![([[2.0, 0.0], [0.0, 2.0]], 0)]),
        ((11, 5), vec![([[0.0, 2.0], [2.0, 0.0]], 0)]),
    ]);
    let mut square_curves = Vec::new();
    for (index, start) in square_points.iter().enumerate() {
        let id = 20 + u32::try_from(index).expect("square index");
        let next = square_points[(index + 1) % square_points.len()];
        solved_vertices.insert(
            3 + u32::try_from(index).expect("square index"),
            [start[0], start[1], 0.0],
        );
        native_pcurves.insert((id, 5), vec![([*start, next], 0)]);
        square_curves.push(Curve {
            parameter_range: None,
            id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(start[0], start[1], 0.0),
                    Vector3::new((next[0] - start[0]) / 6.0, (next[1] - start[1]) / 6.0, 0.0),
                )
                .expect("valid LineCurve fixture"),
            )),
            source_object: None,
        });
    }
    let circle = Curve {
        parameter_range: Some(
            cadmpeg_ir::topology::IncreasingParameterInterval::new([
                0.0,
                std::f64::consts::FRAC_PI_2,
            ])
            .expect("quarter turn"),
        ),
        id: CurveId::mint("creo:visibgeom:curve#10".to_owned()).expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("valid CircleCurve fixture"),
        )),
        source_object: None,
    };
    let line = Curve {
        parameter_range: None,
        id: CurveId::mint("creo:visibgeom:curve#11".to_owned()).expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.0, 0.0, 0.0),
                Vector3::new(
                    -std::f64::consts::FRAC_1_SQRT_2,
                    std::f64::consts::FRAC_1_SQRT_2,
                    0.0,
                ),
            )
            .expect("valid LineCurve fixture"),
        )),
        source_object: None,
    };
    let mut model_curves = vec![circle, line];
    model_curves.extend(square_curves);
    let typed_nonlinear_curve_ids = BTreeSet::from([10]);
    let curve_positions = crate::decode::uniqueness::NumberedIdentityPositions::new(
        model_curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let evidence = NativeCurveEvidence {
        typed_nonlinear_curve_ids: &typed_nonlinear_curve_ids,
        model_curves: &model_curves,
        curve_positions: &curve_positions,
        source_carriers: &source_carriers,
    };
    let ordered = ordered_native_parameter_face_loops_service(
        &[&segment_loop, &square_loop],
        5,
        &surface,
        &incidence,
        &solved_vertices,
        &native_pcurves,
        evidence,
    )
    .expect("the square strictly contains the circumscribed segment");
    assert_eq!(ordered[0].half_edges()[0].curve_id, 20);
    assert_eq!(ordered[1].half_edges()[0].curve_id, 10);
}
