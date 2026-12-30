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
    let losses = &result.report().losses;
    assert!(
        losses
            .iter()
            .any(|loss| loss.message.contains("missing or unreadable surface")),
        "withheld face note must state missing surface cause: {losses:?}"
    );
}

#[test]
fn alias_to_damaged_cylinder_withholds_face_and_keeps_other_face() {
    let mut stream = b5_closed_triangle_stream();
    let tail_at = stream.len() - 45;
    let tail = stream.split_off(tail_at);
    // Damaged cylinder 101, alias 102 -> 101, loop 401 and face 501 on alias 102.
    let mut cyl = vec![0x81];
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, f64::NAN] {
        cyl.extend(value.to_le_bytes());
    }
    for value in [0.0_f64, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0] {
        cyl.extend(value.to_le_bytes());
    }
    append_b5_record(&mut stream, 0x28, 101, &cyl);
    let mut alias_payload = vec![0x81];
    alias_payload.extend_from_slice(&b5_object_ref(101));
    append_b5_record(&mut stream, 0x2e, 102, &alias_payload);
    let mut loop_payload = vec![0x83];
    loop_payload.extend_from_slice(&b5_object_ref(200));
    loop_payload.extend_from_slice(&b5_object_ref(300));
    loop_payload.extend_from_slice(&b5_object_ref(102));
    loop_payload.extend_from_slice(&[
        0x83, 0x05, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00, 0x01,
    ]);
    append_b5_record(&mut stream, 0x62, 401, &loop_payload);
    let mut face_payload = vec![0x82];
    face_payload.extend_from_slice(&b5_object_ref(102));
    face_payload.extend_from_slice(&b5_object_ref(401));
    face_payload.push(0x05);
    append_b5_record(&mut stream, 0x5f, 501, &face_payload);
    stream.extend(tail);

    let result = CatiaCodec
        .decode(
            &mut Cursor::new(object_main_catpart(&stream)),
            &DecodeOptions::default(),
        )
        .expect("decode with alias to damaged cylinder");
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "valid face 500 must still transfer when alias 102 points to damaged cylinder 101"
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("missing or unreadable surface")));
}
