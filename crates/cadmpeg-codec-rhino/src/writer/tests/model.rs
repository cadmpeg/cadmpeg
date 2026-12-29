// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the writable brep model the encoder builds from CADIR.

use super::right_triangle_sheet;
use crate::writer::model::WritableModel;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::EdgeCarrier;

#[track_caller]
fn assert_writer_limit(ir: &cadmpeg_ir::document::CadIr, expectation: &str) {
    let error = WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .err()
    .expect(expectation);
    assert!(matches!(error, cadmpeg_core::CodecError::NotImplemented(_)));
}

#[test]
fn zero_length_edge_parameter_range_is_a_writer_limit() {
    let mut ir = right_triangle_sheet();
    let curve = ir.geometry.edges[0]
        .curve()
        .expect("polygon edge has a curve")
        .clone();
    ir.geometry.edges[0].carrier =
        EdgeCarrier::new(Some(curve), Some([0.0, 0.0])).expect("equal endpoints are admitted");

    assert_writer_limit(&ir, "Rhino cannot write a zero-length domain");
}

#[test]
fn admitted_unit_direction_outside_rhino_bound_is_a_writer_limit() {
    let mut ir = right_triangle_sheet();
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0 + 5.0e-10, 0.0, 0.0),
        )
        .expect("the IR unit-direction bound admits this direction"),
    ));

    assert_writer_limit(&ir, "Rhino uses a tighter direction bound");
}

#[test]
fn admitted_frame_outside_rhino_bound_is_a_writer_limit() {
    let mut ir = right_triangle_sheet();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0 + 5.0e-10),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("the IR orthonormal-frame bound admits this frame"),
    ));

    assert_writer_limit(&ir, "Rhino uses a tighter frame bound");
}

#[test]
fn single_face_resolves_arena_permutations_in_traversal_order() {
    let mut ir = right_triangle_sheet();
    let initial = WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .expect("writable triangle");
    let expected = super::super::brep_payload(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &initial,
        super::super::brep_bbox(&initial),
        crate::RhinoArchiveVersion::V8,
        &std::collections::HashMap::new(),
        &mut Vec::new(),
    )
    .expect("triangle payload");
    ir.geometry.vertices.reverse();
    ir.geometry.edges.reverse();
    ir.geometry.coedges.reverse();
    let model = WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .expect("references resolve independently of arena order");
    let actual = super::super::brep_payload(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &model,
        super::super::brep_bbox(&model),
        crate::RhinoArchiveVersion::V8,
        &std::collections::HashMap::new(),
        &mut Vec::new(),
    )
    .expect("permuted triangle payload");
    assert_eq!(actual.body, expected.body);
    assert_eq!(actual.direct, expected.direct);
    assert_eq!(model.loops[0].coedges, vec![0, 1, 2]);
    for (position, edge) in model.edges.iter().enumerate() {
        assert_eq!(edge.start, position);
        assert_eq!(edge.end, (position + 1) % 3);
        assert_eq!(edge.uses, vec![position]);
    }
}

#[test]
fn a_face_of_another_shell_is_an_inconsistent_ownership_graph() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    for face in &mut ir.geometry.faces {
        face.name = None;
    }
    assert!(WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .is_ok());
    ir.geometry.faces[0].shell =
        cadmpeg_ir::ids::ShellId::mint("test:model:shell#other").expect("identity grammar");
    let error = WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .err()
    .expect("a face of another shell is inconsistent");
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
}

#[test]
fn edge_endpoint_check_uses_euclidean_distance() {
    let mut ir = right_triangle_sheet();
    let tol = ir.tolerances.linear.get();
    let d = 0.8 * tol;
    // Per-axis delta d <= tol, Euclidean distance sqrt(2)*d > tol.
    ir.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(d, d, 0.0)).expect("finite"),
    );
    let model = WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .expect("model builds with widened vertex tolerance");
    assert!(
        !model
            .losses
            .iter()
            .any(|loss| loss.code.to_string().contains("record.invalid")),
        "per-axis band (tol, sqrt(3)*tol] must stay accepted without record.invalid: {:?}",
        model.losses
    );
    assert!(
        model.losses.iter().any(|loss| {
            loss.code == crate::loss::RhinoLossCode::VertexToleranceWidened.kind()
                && loss.message.contains("edge ")
        }),
        "expected vertex-tolerance-widened note for band (tol, sqrt(3)*tol], got {:?}",
        model.losses
    );
    let expected = (d * d + d * d).sqrt();
    let widened = model.vertices[0]
        .tolerance
        .expect("vertex tolerance must be widened")
        .get();
    assert!(
        widened >= expected * (1.0 - 1.0e-12),
        "expected widened vertex tolerance >= {expected}, got {widened}"
    );

    // Outside the per-axis box (|dx| = 1.1*tol > tol) must still report record.invalid.
    let mut far_ir = right_triangle_sheet();
    far_ir.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.1 * tol, 0.0, 0.0)).expect("finite"),
    );
    let far_model = WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &far_ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .expect("model builds with findings");
    assert!(
        far_model.losses.iter().any(|loss| {
            loss.code.to_string().contains("record.invalid")
                && loss.message.contains("edge ")
                && loss.message.contains("endpoints disagree")
        }),
        "expected edge endpoint record.invalid outside per-axis box, got {:?}",
        far_model.losses
    );
}

#[test]
fn shared_vertex_widening_does_not_expand_later_edge_check() {
    let build = |rotate: bool| {
        let mut ir = right_triangle_sheet();
        let tol = ir.tolerances.linear.get();
        let first_shift = Point3::new(0.9 * tol, 0.9 * tol, 0.9 * tol);
        let second_shift = Point3::new(1.4 * tol, 0.0, 0.0);
        let range0 = ir.geometry.edges[0].param_range().expect("range0").get();
        let range2 = ir.geometry.edges[2].param_range().expect("range2").get();
        ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                1,
                vec![range0[0], range0[0], range0[1], range0[1]],
                vec![first_shift, Point3::new(2.0, 0.0, 0.0)],
                None,
                false,
            )
            .expect("edge 0 curve"),
        ));
        ir.geometry.curves[2].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                1,
                vec![range2[0], range2[0], range2[1], range2[1]],
                vec![Point3::new(0.0, 2.0, 0.0), second_shift],
                None,
                false,
            )
            .expect("edge 2 curve"),
        ));
        if rotate {
            if let cadmpeg_ir::topology::LoopBoundary::Ring(ref mut ring) =
                ir.geometry.loops[0].boundary
            {
                let mut coedges = ring.coedges().to_vec();
                coedges.rotate_left(2);
                *ring = cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new())
                    .expect("rotated loop ring");
            }
        }
        let model = WritableModel::try_new(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ir,
            &crate::writer::model::TrimChecks::default(),
            true,
        )
        .expect("model builds");
        (tol, model)
    };

    for rotate in [false, true] {
        let (tol, model) = build(rotate);
        let widened_notes: Vec<_> = model
            .losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::RhinoLossCode::VertexToleranceWidened.kind()
                    && loss.message.contains("edge ")
            })
            .collect();
        let invalid_notes: Vec<_> = model
            .losses
            .iter()
            .filter(|loss| {
                loss.code.to_string().contains("record.invalid")
                    && loss.message.contains("edge ")
                    && loss.message.contains("endpoints disagree")
            })
            .collect();
        assert_eq!(
            widened_notes.len(),
            1,
            "rotate={rotate}: expected exactly 1 widened note (for edge 0), got {:?}",
            model.losses
        );
        assert!(
            widened_notes[0].message.contains("edge#polygon.0"),
            "rotate={rotate}: expected widening note for edge 0, got {:?}",
            widened_notes[0]
        );
        assert_eq!(
            invalid_notes.len(),
            1,
            "rotate={rotate}: edge 2 must stay invalid regardless of edge order, got {:?}",
            model.losses
        );
        assert!(
            invalid_notes[0].message.contains("edge#polygon.2"),
            "rotate={rotate}: expected invalid note for edge 2, got {:?}",
            invalid_notes[0]
        );
        let widened = model
            .vertices
            .iter()
            .find(|v| v.source.id.as_str().ends_with("vertex#polygon.0"))
            .expect("vertex 0")
            .tolerance
            .expect("vertex 0 must be widened")
            .get();
        let expected = (3.0_f64 * (0.9 * tol) * (0.9 * tol)).sqrt();
        assert!(
            widened >= expected * (1.0 - 1.0e-12)
                && widened <= 3.0_f64.sqrt() * tol * (1.0 + 1.0e-12),
            "rotate={rotate}: widened tolerance {widened} out of expected band [{expected}, {}]",
            3.0_f64.sqrt() * tol
        );
    }
}

#[test]
fn single_face_planar_sheet_reports_degenerate_area() {
    let ir = super::polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
    ]);
    let model = WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .expect("model builds with findings");
    assert!(
        model
            .losses
            .iter()
            .any(|loss| loss.message.contains("degenerate planar area")),
        "expected degenerate planar area finding for single-face sheet, got {:?}",
        model.losses
    );
}

#[test]
fn multi_face_solid_curve_count_error_does_not_say_planar_sheet() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    for face in &mut ir.geometry.faces {
        face.name = None;
    }
    let shared_curve = ir.geometry.edges[0].curve().expect("edge 0 curve").clone();
    let range = ir.geometry.edges[1].param_range().map(|r| r.get());
    ir.geometry.edges[1].carrier =
        EdgeCarrier::new(Some(shared_curve), range).expect("shared curve carrier");
    let error = WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .err()
    .expect("shared edge curve must fail");
    let text = error.to_string();
    assert!(
        text.contains("one distinct curve per edge")
            && !text.contains("planar sheet")
            && !text.contains("line curve"),
        "misleading error text: {text}"
    );
}
