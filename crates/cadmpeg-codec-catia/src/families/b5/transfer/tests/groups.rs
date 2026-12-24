// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::topology::BodyKind;

use crate::families::b5::graph::body_groups::B5BodyGroup;
use crate::families::b5::transfer::{transfer_groups, GroupTransfer};
use crate::families::object_frames::object_stream_frames;
use crate::test_support::test_b5::{
    append_b5_record, b5_closed_triangle_stream_with_native_vertex_chain, b5_object_ref,
};

fn group(object_id: u32, face: u32, shown: bool) -> B5BodyGroup {
    B5BodyGroup {
        object_id,
        faces: vec![face],
        complete: true,
        shown,
        solid: true,
        chart_senses: std::collections::BTreeMap::new(),
    }
}

fn append_face(bytes: &mut Vec<u8>, id: u32, loop_id: u32) {
    let mut face = vec![0x82];
    face.extend(b5_object_ref(100));
    face.extend(b5_object_ref(loop_id));
    face.push(0x05);
    append_b5_record(bytes, 0x5f, id, &face);
}

fn transferred(groups: &[B5BodyGroup]) -> (cadmpeg_ir::CadIr, GroupTransfer) {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    // The loop of the second face is not in the stream.
    append_face(&mut bytes, 510, 410);
    let (complete, ir, outcome) = transferred_from(&bytes, groups);
    assert!(!complete);
    (ir, outcome)
}

fn transferred_from(
    bytes: &[u8],
    groups: &[B5BodyGroup],
) -> (bool, cadmpeg_ir::CadIr, GroupTransfer) {
    crate::test_support::with_service_context(|ctx| {
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let mut graph = crate::families::b5::graph::parse(ctx, bytes, &mut refusal)
            .expect("parse the graph")
            .expect("B5 graph");
        let complete = graph.complete;
        let mut ir = cadmpeg_ir::CadIr::empty();
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        let outcome = transfer_groups(
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut graph,
            &groups.iter().collect::<Vec<_>>(),
            &UnknownId::mint("catia:payload:unknown#test".to_string()).expect("identity"),
            &mut refusal,
            &mut admission,
        )
        .expect("source limits admit the graph");
        (complete, ir, outcome)
    })
}

#[test]
fn a_closed_group_transfers_beside_a_group_that_does_not_close() {
    let (ir, outcome) = transferred(&[group(910, 510, true), group(900, 500, true)]);
    assert_eq!(outcome.transferred, [500]);
    assert_eq!(outcome.refused, [510]);
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one body");
    };
    assert_eq!(body.id.as_str(), "catia:b5:body#900");
    assert_eq!(body.visible, None);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.regions[0].body, body.id);
}

#[test]
fn a_closed_group_without_a_volume_roster_is_a_sheet() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    let frame = object_stream_frames(&bytes)
        .find(|frame| frame.class == 0x62)
        .expect("loop frame");
    let loop_payload = bytes[frame.start + 8..frame.end].to_vec();
    append_b5_record(&mut bytes, 0x62, 401, &loop_payload);
    append_face(&mut bytes, 501, 401);
    for (solid, kind) in [(true, BodyKind::Solid), (false, BodyKind::Sheet)] {
        let group = B5BodyGroup {
            faces: vec![500, 501],
            solid,
            ..group(900, 500, true)
        };
        let (_, ir, _) = transferred_from(&bytes, &[group]);
        assert_eq!(ir.geometry.bodies[0].kind, kind);
        assert_eq!(ir.geometry.faces.len(), 2);
    }
}

#[test]
fn a_volume_whose_edges_have_four_uses_is_a_solid() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    let frame = object_stream_frames(&bytes)
        .find(|frame| frame.class == 0x62)
        .expect("loop frame");
    let loop_payload = bytes[frame.start + 8..frame.end].to_vec();
    for (face, loop_id) in [(501, 401), (502, 402), (503, 403)] {
        append_b5_record(&mut bytes, 0x62, loop_id, &loop_payload);
        append_face(&mut bytes, face, loop_id);
    }
    for (solid, kind) in [(true, BodyKind::Solid), (false, BodyKind::General)] {
        let group = B5BodyGroup {
            faces: vec![500, 501, 502, 503],
            solid,
            ..group(900, 500, true)
        };
        let (_, ir, _) = transferred_from(&bytes, &[group]);
        assert_eq!(ir.geometry.bodies[0].kind, kind);
        assert_eq!(ir.geometry.faces.len(), 4);
    }
}

#[test]
fn a_group_that_the_part_does_not_show_is_a_hidden_body() {
    let (ir, _) = transferred(&[group(900, 500, false)]);
    assert_eq!(ir.geometry.bodies[0].visible, Some(false));
}

#[test]
fn a_face_of_an_earlier_group_closes_no_second_group() {
    let (ir, outcome) = transferred(&[group(900, 500, true), group(910, 500, true)]);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(outcome.refused, [500]);
}

#[test]
fn a_vertex_off_its_edge_curve_names_the_face_of_the_edge() {
    let (mut ir, _) = transferred(&[group(900, 500, true)]);
    let faulted = |ir: &mut cadmpeg_ir::CadIr| {
        crate::test_support::with_service_context(|ctx| {
            crate::assemble::inadmissible_faces(ctx, ir, &[])
        })
        .expect("source limits admit the check")
    };
    assert_eq!(faulted(&mut ir), None);
    let point = &mut ir.geometry.points[0];
    let position = point.position().get();
    *point = cadmpeg_ir::topology::Point::new(
        point.id.clone(),
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            position.x + 5.0,
            position.y + 5.0,
            position.z + 5.0,
        ))
        .expect("finite"),
        None,
    );
    let faces = faulted(&mut ir).expect("inadmissible model");
    assert_eq!(
        faces
            .iter()
            .map(cadmpeg_ir::ids::FaceId::as_str)
            .collect::<Vec<_>>(),
        ["catia:b5:face#500"]
    );
}

#[test]
fn an_earlier_failed_group_keeps_shared_faces_for_a_later_closed_group() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    append_face(&mut bytes, 510, 410);
    let incomplete = B5BodyGroup {
        object_id: 910,
        faces: vec![500, 510],
        complete: true,
        shown: true,
        solid: true,
        chart_senses: std::collections::BTreeMap::new(),
    };
    let closed = group(900, 500, true);
    let (_, ir, outcome) = transferred_from(&bytes, &[incomplete, closed]);
    assert_eq!(outcome.transferred, [500]);
    assert_eq!(outcome.refused, [500, 510]);
    assert_eq!(outcome.refused_alone.into_iter().collect::<Vec<_>>(), [910]);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].id.as_str(), "catia:b5:body#900");
}

#[test]
fn a_missing_point_referenced_by_a_vertex_names_the_incident_face() {
    let (mut ir, _) = transferred(&[group(900, 500, true)]);
    ir.geometry.points.remove(0);
    let faces = crate::test_support::with_service_context(|ctx| {
        crate::assemble::inadmissible_faces(ctx, &mut ir, &[])
    })
    .expect("source limits admit the check")
    .expect("inadmissible model");
    assert_eq!(
        faces
            .iter()
            .map(cadmpeg_ir::ids::FaceId::as_str)
            .collect::<Vec<_>>(),
        ["catia:b5:face#500"]
    );
}
