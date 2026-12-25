// SPDX-License-Identifier: Apache-2.0
//! Wires that no face owns.

use super::{
    append_consolidated_line_profiles, attach_standalone_wires, consolidated_line_profiles,
    with_admission, AnnotationBuilder, CadIr, Curve, CurveGeometry, CurveId, NurbsCurve, Point3,
    SolvedCurveGeometry, Vector3,
};

fn standalone_wire_face_losses(main: &[u8], extra_carriers: &[u8], expect_face_loss: bool) {
    let mut carriers = crate::test_support::test_b2::b2_line_profile_stream();
    carriers.extend_from_slice(extra_carriers);
    let bytes = crate::test_support::test_container::standard_catpart_from_streams(main, &carriers);
    crate::test_support::with_service_context(|ctx| {
        let scan = crate::container::scan_bytes(ctx, bytes).expect("complete container");
        let output = crate::families::freeform::try_decode_freeform_surfaces(
            ctx,
            &scan,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("freeform transfer")
        .expect("standalone wire route");
        assert_eq!(output.ir.geometry.bodies.len(), 1);
        assert_eq!(
            output.ir.geometry.bodies[0].kind,
            cadmpeg_ir::topology::BodyKind::Wire
        );
        assert_eq!(output.ir.geometry.edges.len(), 1);
        assert!(output.ir.geometry.faces.is_empty());
        let loss_count = output
            .report
            .losses
            .iter()
            .filter(|loss| loss.code == crate::loss::CatiaLossCode::TopologyGraphNotBuilt.kind())
            .count();
        assert_eq!(loss_count, usize::from(expect_face_loss));
    });
}

/// A `b2 03 16` polyline over the knots 0, 1, and 3 with poles at `x`
/// equal to the knot.
fn free_spline(marker: &[u8], ordinals: [u8; 2], limits: [f64; 2]) -> Vec<u8> {
    let mut payload = [&[0x05, 0x0d][..], marker].concat();
    payload.extend([0.0_f64, 1.0, 3.0].map(f64::to_le_bytes).concat());
    payload.push(0x01);
    for x in [0.0_f64, 1.0, 3.0] {
        payload.extend([x, 0.0, 0.0].map(f64::to_le_bytes).concat());
    }
    payload.extend(ordinals.map(|ordinal| 4 * ordinal + 1));
    payload.extend(
        [limits[0], limits[1], 1.0, 0.0]
            .map(f64::to_le_bytes)
            .concat(),
    );
    payload.extend([0x00, 0x07]);
    let length = u8::try_from(payload.len()).expect("a short record");
    [&[0xb2, 0x03, 0x16, length, 0x05][..], &payload].concat()
}

#[test]
fn a_free_spline_becomes_a_wire_between_its_stored_limits() {
    for (splines, wires, unresolved) in [
        (
            vec![free_spline(&[0x0c], [1, 2], [0.25, 0.5])],
            &[[0.25, 1.5]][..],
            0,
        ),
        (
            vec![free_spline(&[0x08, 0x05], [1, 1], [0.0, 2.0])],
            &[[1.0, 3.0]],
            0,
        ),
        (vec![free_spline(&[0x0c], [1, 2], [0.0, 3.0])], &[], 1),
        (
            vec![
                free_spline(&[0x0c], [1, 2], [0.0, 3.0]),
                free_spline(&[0x0c], [1, 2], [0.0, 2.0]),
            ],
            &[[0.0, 3.0]],
            1,
        ),
    ] {
        let bytes = crate::test_support::test_container::standard_catpart_from_streams(
            &[],
            &splines.concat(),
        );
        crate::test_support::with_service_context(|ctx| {
            let scan = crate::container::scan_bytes(ctx, bytes).expect("complete container");
            let mut refusal = crate::nurbs::LaneRefusals::new();
            let output =
                crate::families::freeform::try_decode_freeform_surfaces(ctx, &scan, &mut refusal)
                    .expect("freeform transfer")
                    .expect("standalone wire route");
            let geometry = &output.ir.geometry;
            assert_eq!(geometry.curves.len(), splines.len());
            assert_eq!(geometry.edges.len(), wires.len());
            for (edge, wire) in geometry.edges.iter().zip(wires) {
                let range = edge.param_range().expect("a bounded edge").get();
                assert_eq!(range, *wire);
                let ends = edge.ends.as_ref().expect("two ends");
                for (id, x) in [&ends.start, &ends.end].into_iter().zip(range) {
                    let vertex = geometry.vertices.iter().find(|vertex| vertex.id == *id);
                    let point = &vertex.expect("a stored vertex").point;
                    let point = geometry.points.iter().find(|stored| stored.id == *point);
                    assert_eq!(
                        point.expect("a stored point").position().get(),
                        Point3::new(x, 0.0, 0.0)
                    );
                }
            }
            let notes = refusal.take_notes();
            assert_eq!(notes.len(), unresolved);
            assert!(notes.iter().all(|note| {
                note.code == crate::loss::CatiaLossCode::GeometryParameterRangeInvalid.kind()
            }));
        });
    }
}

#[test]
fn standalone_wires_report_missing_fbb_faces() {
    standalone_wire_face_losses(
        &crate::test_support::test_container::main_stream(),
        &[],
        true,
    );
}

#[test]
fn standalone_wires_with_unowned_plane_have_no_face_loss() {
    standalone_wire_face_losses(
        &[],
        &crate::test_support::test_b2::b2_plane_carrier_stream(),
        false,
    );
}

#[test]
fn standalone_wires_report_missing_surface_roster_faces() {
    standalone_wire_face_losses(
        &crate::test_support::test_container::surf_stream(),
        &[],
        true,
    );
}

#[test]
fn standalone_wires_without_face_evidence_have_no_face_loss() {
    standalone_wire_face_losses(&[], &[], false);
}

#[test]
fn standalone_wires_report_missing_consolidated_non_datum_faces() {
    let mut face = vec![0xb2, 0x03, 0x5f, 0x04, 0x05, 0x82, 0x05, 0x03, 0x05];
    face.extend(crate::test_support::test_b2::b2_plane_carrier_stream());
    standalone_wire_face_losses(&[], &face, true);
}

#[test]
fn standalone_wires_with_datum_face_have_no_face_loss() {
    let mut datum = vec![0xb2, 0x83, 0x5f, 0x04, 0x05, 0x82, 0x05, 0x03, 0x05];
    datum.extend(crate::test_support::test_b2::b2_plane_carrier_stream());
    standalone_wire_face_losses(&[], &datum, false);
}

#[test]
fn standalone_clamped_curve_becomes_a_valid_wire_edge() {
    let mut ir = CadIr::empty();
    let curve_id = CurveId::mint("catia:test:curve#0".to_string()).expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(2.0, 3.0, 5.0), Point3::new(7.0, 11.0, 13.0)],
                None,
                false,
            )
            .expect("valid linear NURBS"),
        )),
        source_object: None,
    });
    assert!(with_admission(|admission| attach_standalone_wires(
        &mut ir,
        &mut AnnotationBuilder::new(),
        &[(curve_id, [0.0, 1.0], 17)],
        admission
    ))
    .expect("attach standalone wires"));
    assert_eq!(
        ir.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Wire
    );
    assert_eq!(
        ir.geometry.shells[0]
            .wire_edges()
            .cloned()
            .collect::<Vec<_>>(),
        [ir.geometry.edges[0].id.clone()]
    );
    assert_eq!(
        ir.geometry.points[1].position().get(),
        Point3::new(2.0, 3.0, 5.0)
    );
    assert_eq!(
        ir.geometry.points[0].position().get(),
        Point3::new(7.0, 11.0, 13.0)
    );
    ir.finalize();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let validation = cadmpeg_ir::validate_neutral(&ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
}

#[test]
fn a_full_turn_wire_is_a_closed_edge_without_vertices() {
    let circle = |ir: &mut CadIr, range| {
        let curve_id = CurveId::mint("catia:test:curve#0").expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::new(
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
                        .expect("finite"),
                    cadmpeg_ir::units::OrthonormalFrame3::new(
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("orthonormal"),
                    cadmpeg_ir::scalar::PositiveLength::new(4.0).expect("positive"),
                ),
            )),
            source_object: None,
        });
        assert!(with_admission(|admission| attach_standalone_wires(
            ir,
            &mut AnnotationBuilder::new(),
            &[(curve_id, range, 17)],
            admission
        ))
        .expect("attach standalone wires"));
        ir.finalize();
        cadmpeg_ir::examples::add_document_root(ir);
        let validation = cadmpeg_ir::validate_neutral(ir).expect("validate the neutral model");
        assert!(validation.is_ok(), "{:?}", validation.findings);
    };
    let mut full = CadIr::empty();
    circle(&mut full, [0.5, 0.5 + std::f64::consts::TAU]);
    assert!(full.geometry.vertices.is_empty() && full.geometry.points.is_empty());
    assert_eq!(full.geometry.edges[0].ends, None);
    assert_eq!(full.geometry.edges[0].param_range(), None);

    let mut arc = CadIr::empty();
    circle(&mut arc, [0.5, 3.0]);
    assert_eq!(arc.geometry.vertices.len(), 2);
    assert!(arc.geometry.edges[0].param_range().is_some());
}

#[test]
fn rejected_later_wire_leaves_all_topology_arenas_unchanged() {
    let mut ir = CadIr::empty();
    let curve_id = CurveId::mint("catia:test:curve#0").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                None,
                false,
            )
            .expect("valid linear NURBS"),
        )),
        source_object: None,
    });
    let before = ir.clone();
    assert!(!with_admission(|admission| attach_standalone_wires(
        &mut ir,
        &mut AnnotationBuilder::new(),
        &[(curve_id.clone(), [0.0, 1.0], 0), (curve_id, [1.0, 0.0], 1)],
        admission
    ))
    .expect("attach standalone wires"));
    assert_eq!(ir, before);
}

#[test]
fn consolidated_line_profile_retains_its_stored_wire_interval() {
    let mut ir = CadIr::empty();
    let bytes = crate::test_support::test_b2::b2_line_profile_stream();
    let profiles =
        consolidated_line_profiles(&bytes, &crate::wire::records::consolidated_records(&bytes))
            .expect("compute the consolidated line profiles");
    let wires = profiles
        .iter()
        .map(|profile| (profile.curve.id.clone(), profile.range, profile.pos))
        .collect::<Vec<_>>();
    with_admission(|admission| {
        append_consolidated_line_profiles(
            &mut ir,
            &mut AnnotationBuilder::new(),
            profiles,
            admission,
        )
    })
    .expect("append consolidated line profiles");
    assert_eq!(wires.len(), 1);
    assert!(with_admission(|admission| attach_standalone_wires(
        &mut ir,
        &mut AnnotationBuilder::new(),
        &wires,
        admission
    ))
    .expect("attach standalone wires"));
    assert_eq!(
        ir.geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([-4.0, 9.0])
    );
    let expected_start = Point3::new(1.0, -0.4, -0.2);
    let expected_end = Point3::new(1.0, 7.4, 10.2);
    for (actual, expected) in [
        (ir.geometry.points[1].position().get(), expected_start),
        (ir.geometry.points[0].position().get(), expected_end),
    ] {
        assert!((actual.x - expected.x).abs() < 1.0e-12);
        assert!((actual.y - expected.y).abs() < 1.0e-12);
        assert!((actual.z - expected.z).abs() < 1.0e-12);
    }
    ir.finalize();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let validation = cadmpeg_ir::validate_neutral(&ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
}
