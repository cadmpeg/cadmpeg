// SPDX-License-Identifier: Apache-2.0
//! B5 dump tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::CatiaLossCode;
use crate::test_support::test_b5::{
    append_b5_record, b5_closed_triangle_stream, b5_closed_triangle_stream_over_edges,
    b5_object_ref,
};
use crate::test_support::test_container::object_main_catpart;
use crate::CatiaCodec;

#[test]
fn b5_route_propagates_topology_entity_refusal() {
    let mut stream = b5_closed_triangle_stream();
    append_b5_record(
        &mut stream,
        0x5e,
        900,
        &[
            0x85, 0x81, 0x18, 0x85, 0x03, 0x18, 0x85, 0x03, 0x81, 0x81, 0x2a,
        ],
    );
    append_b5_record(&mut stream, 0x5d, 901, &[0x81, 0x81, 0x04]);
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 1;
    let error = CatiaCodec
        .decode(
            &mut Cursor::new(object_main_catpart(&stream)),
            &DecodeOptions {
                policy,
                ..DecodeOptions::default()
            },
        )
        .expect_err("retained source consumes the sole entity allowance");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                && limit.operation == "admit CATIA family model entity"
    ));
}

/// A `b5 03` object id reaches the neutral model as an unpadded decimal key, so
/// an edge triple such as `9`, `10`, `11` is emitted in ascending native order
/// and sorts the other way. The route must still transfer the topology: a
/// cross-reference is an id string, so arena order carries no reference
/// semantics and the pipeline restores it.

#[test]
fn decode_float_packed_stream_transfers_topology_under_decimal_object_ids() {
    let mut stream = b5_closed_triangle_stream_over_edges([9, 10, 11]);
    append_b5_record(
        &mut stream,
        0x5e,
        900,
        &[
            0x85, 0x81, 0x18, 0x85, 0x03, 0x18, 0x85, 0x03, 0x81, 0x81, 0x2a,
        ],
    );
    append_b5_record(&mut stream, 0x5d, 901, &[0x81, 0x81, 0x04]);
    crate::test_support::test_b5::parsed_graph(&stream);

    let result = CatiaCodec
        .decode(
            &mut Cursor::new(object_main_catpart(&stream)),
            &DecodeOptions::default(),
        )
        .expect("decode object-stream topology");

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert_eq!(result.ir().geometry.pcurves.len(), 3);
    assert_eq!(
        result
            .ir()
            .geometry
            .edges
            .iter()
            .map(|edge| edge.id.as_str())
            .collect::<Vec<_>>(),
        ["catia:b5:edge#10", "catia:b5:edge#11", "catia:b5:edge#9"]
    );
    assert!(!crate::test_support::blocks_shape_transfer(result.report()));
    crate::test_support::assert_neutral_valid(result.ir());
}

#[test]
fn an_unclosed_b5_graph_gives_up_its_face_records() {
    let mut stream = b5_closed_triangle_stream();
    let mut face_payload = vec![0x82];
    face_payload.extend_from_slice(&b5_object_ref(100));
    face_payload.extend_from_slice(&b5_object_ref(400));
    face_payload.push(0x03);
    append_b5_record(&mut stream, 0x5f, 902, &face_payload);
    let bytes = object_main_catpart(&stream);
    let names_face =
        |message: &str, face: &str| message.split_whitespace().any(|token| token == face);

    let admitted = CatiaCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .expect("a default decode admits the unclosed graph");
    let losses = &admitted.report().losses;
    assert!(!losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::TopologyB5GraphUnclosed.kind()));
    for face in ["catia:b5:face#500", "catia:b5:face#902"] {
        let charges = losses
            .iter()
            .filter(|loss| {
                cadmpeg_ir::unknown::part::gives_up(&loss.code) && names_face(&loss.message, face)
            })
            .collect::<Vec<_>>();
        assert_eq!(charges.len(), 1, "one give-up names {face}: {losses:?}");
        assert_eq!(
            charges[0].code,
            cadmpeg_ir::unknown::part::record_undecoded_kind()
        );
        assert_eq!(charges[0].severity, cadmpeg_ir::report::Severity::Warning);
    }

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    CatiaCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("a pinned decode admits a graph that the decoder does not close");
}

#[test]
fn one_damaged_cylinder_surface_still_transfers_other_face() {
    let mut stream = b5_closed_triangle_stream();
    let tail_at = stream.len() - 45;
    let tail = stream.split_off(tail_at);
    // Add a damaged cylinder surface (id 101, radius NaN), loop 401, and face 501.
    let mut cyl = vec![0x81];
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, f64::NAN] {
        cyl.extend(value.to_le_bytes());
    }
    for value in [0.0_f64, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0] {
        cyl.extend(value.to_le_bytes());
    }
    append_b5_record(&mut stream, 0x28, 101, &cyl);
    let mut loop_payload = vec![0x83];
    loop_payload.extend_from_slice(&b5_object_ref(200));
    loop_payload.extend_from_slice(&b5_object_ref(300));
    loop_payload.extend_from_slice(&b5_object_ref(101));
    loop_payload.extend_from_slice(&[
        0x83, 0x05, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00, 0x01,
    ]);
    append_b5_record(&mut stream, 0x62, 401, &loop_payload);
    let mut face_payload = vec![0x82];
    face_payload.extend_from_slice(&b5_object_ref(101));
    face_payload.extend_from_slice(&b5_object_ref(401));
    face_payload.push(0x05);
    append_b5_record(&mut stream, 0x5f, 501, &face_payload);
    stream.extend(tail);

    let result = CatiaCodec
        .decode(
            &mut Cursor::new(object_main_catpart(&stream)),
            &DecodeOptions::default(),
        )
        .expect("decode with one damaged cylinder");
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "valid face 500 must still transfer when cylinder 101 has NaN radius"
    );
}

#[test]
fn offset_to_missing_surface_withholds_face_and_keeps_other_face() {
    use crate::families::b5::graph::{
        B5OffsetCarrierKind, B5OffsetSurface, B5Pcurve, B5PcurveParameterization,
    };
    use crate::test_support::test_b5;

    let mut graph = crate::test_support::with_service_context(|ctx| {
        crate::families::b5::graph::parse(
            ctx,
            &b5_closed_triangle_stream(),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("parse")
    .expect("graph");
    // Face 501 uses surface 102 (present in graph.surfaces), whose offset chain points
    // to missing source surface 101.
    let plane_100 = graph.surfaces.get(&100).expect("plane 100").clone();
    graph.surfaces.insert(102, plane_100);
    graph.offset_surfaces.insert(
        102,
        B5OffsetSurface {
            object_id: 102,
            carrier_surface: 102,
            source_surface: 101,
            distance: test_b5::finite(1.0),
            carrier_kind: B5OffsetCarrierKind::Plane,
            parameter_bounds: [
                test_b5::increasing([0.0, 1.0]),
                test_b5::increasing([0.0, 1.0]),
            ],
        },
    );
    let pcurve = B5Pcurve {
        object_id: 210,
        surface: 102,
        degree: 1,
        distinct_knots: test_b5::finite_lane(&[0.0, 1.0]),
        multiplicities: vec![2, 2],
        control_points: vec![
            test_b5::finite_vector([0.0, 0.0]),
            test_b5::finite_vector([1.0, 0.0]),
        ],
        weights: None,
        parameter_range: None,
        parameterization: B5PcurveParameterization::Native,
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    };
    graph.pcurves.insert(210, pcurve);
    let mut loop_401 = graph.topology.loops.get(&400).expect("loop 400").clone();
    loop_401.object_id = 401;
    loop_401.surface = 102;
    for member in &mut loop_401.members {
        member.pcurve = 210;
    }
    graph.topology.loops.insert(401, loop_401);
    let mut face_501 = graph.topology.faces[0].clone();
    face_501.object_id = 501;
    face_501.surface = 102;
    face_501.loops = vec![401];
    graph.topology.faces.push(face_501);
    graph.topology.complete = true;

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let payload =
        cadmpeg_ir::ids::UnknownId::mint("catia:payload:unknown#test".to_string()).expect("id");
    let emitted = crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        crate::families::b5::transfer::transfer(
            &mut ir,
            &mut annotations,
            &graph,
            &payload,
            &mut refusal,
            &mut admission,
        )
    })
    .expect("transfer");
    assert!(
        emitted,
        "face 500 must still transfer when offset 102 hits missing source surface 101"
    );
    assert_eq!(ir.geometry.faces.len(), 1);
    let notes = refusal.take_notes();
    let withheld = notes
        .iter()
        .find(|loss| loss.code == crate::loss::CatiaLossCode::TopologyB5FacesWithheld.kind())
        .expect("missing-surface face must emit TopologyB5FacesWithheld");
    assert!(
        withheld
            .message
            .starts_with("1 b5 03 5f face record(s) refer to a missing or unreadable surface"),
        "unexpected withheld face note: {withheld:?}"
    );
}

#[test]
fn transfer_groups_withheld_group_does_not_double_refuse_or_claim_kept_rest() {
    use crate::families::b5::graph::body_groups::B5BodyGroup;

    let mut graph = crate::test_support::with_service_context(|ctx| {
        crate::families::b5::graph::parse(
            ctx,
            &b5_closed_triangle_stream(),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("parse")
    .expect("graph");
    // Both faces keep closed loops matching their pcurves (so graph.closes() is true),
    // but both reference missing surfaces so plan_with_withholding withholds both and
    // returns planned = None.
    let mut loop_401 = graph.topology.loops.get(&400).expect("loop 400").clone();
    loop_401.object_id = 401;
    loop_401.surface = 999;
    let first_pcurve_id = loop_401.members[0].pcurve;
    let mut pcurve_210 = graph.pcurves.get(&first_pcurve_id).expect("pcurve").clone();
    pcurve_210.object_id = 210;
    pcurve_210.surface = 999;
    graph.pcurves.insert(210, pcurve_210);
    for member in &mut loop_401.members {
        member.pcurve = 210;
    }
    graph.topology.loops.insert(401, loop_401);
    let mut bad_face = graph.topology.faces[0].clone();
    bad_face.object_id = 501;
    bad_face.surface = 999;
    bad_face.loops = vec![401];
    graph.topology.faces.push(bad_face);
    let loop_400 = graph.topology.loops.get_mut(&400).expect("loop 400");
    loop_400.surface = 998;
    for member in &loop_400.members {
        if let Some(pcurve) = graph.pcurves.get_mut(&member.pcurve) {
            pcurve.surface = 998;
        }
    }
    graph.topology.faces[0].surface = 998;
    let group = B5BodyGroup {
        object_id: 700,
        faces: vec![500, 501],
        complete: true,
        shown: true,
        solid: false,
        chart_senses: std::collections::BTreeMap::new(),
    };
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let payload =
        cadmpeg_ir::ids::UnknownId::mint("catia:payload:unknown#test".to_string()).expect("id");
    let outcome = crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        crate::families::b5::transfer::transfer_groups(
            &mut ir,
            &mut annotations,
            &mut graph,
            &[&group],
            &payload,
            &mut refusal,
            &mut admission,
        )
    })
    .expect("transfer_groups");
    assert_eq!(outcome.refused, vec![500, 501]);
    let notes = refusal.take_notes();
    let withheld = notes
        .iter()
        .find(|loss| loss.code == crate::loss::CatiaLossCode::TopologyB5FacesWithheld.kind())
        .expect("withheld face note");
    assert!(
        !withheld
            .message
            .contains("remaining closed faces are emitted"),
        "refused group must not claim remaining faces were emitted: {withheld:?}"
    );
}
