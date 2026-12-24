// SPDX-License-Identifier: Apache-2.0
//! B5 dump tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::CatiaLossCode;
use crate::test_support::test_b5::{
    append_b5_record, b5_closed_triangle_stream, b5_closed_triangle_stream_over_edges,
    b5_closed_triangle_stream_with_native_vertex_chain, b5_object_ref,
};
use crate::test_support::test_container::object_main_catpart;
use crate::variant::Variant;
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

#[test]
fn decode_float_packed_stream_transfers_reference_closed_b5_topology() {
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
    crate::test_support::test_b5::parsed_graph(&stream);
    let file = object_main_catpart(&stream);
    let result = crate::test_support::decode_catpart_as(file, Variant::FloatPackedInnerNoFbb);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert_eq!(result.ir().geometry.curves.len(), 3);
    assert!(result.ir().geometry.surfaces.iter().all(|surface| {
        surface.source_object.as_ref().is_some_and(|source| {
            source.format == cadmpeg_ir::codec_id!("catia")
                && source.object_id.as_str().starts_with("cgm-surface:")
        })
    }));
    assert!(result.ir().geometry.curves.iter().all(|curve| {
        curve.source_object.as_ref().is_some_and(|source| {
            source.format == cadmpeg_ir::codec_id!("catia")
                && source.object_id.as_str().starts_with("cgm-edge:")
        })
    }));
    assert_eq!(result.ir().geometry.procedural_curves.len(), 3);
    assert!(result.ir().geometry.procedural_curves.iter().all(|curve| {
        matches!(
            curve.definition(),
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
                ref family,
             ..} if family.context().sides()[0].surface.is_some()
                && family.context().sides()[0].pcurve.is_some()
                && family.context().sides()[1].surface.is_none()
        )
    }));
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert_eq!(result.ir().geometry.pcurves.len(), 3);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::RESOLVED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_03_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::RESOLVED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_05_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::RESOLVED_OBJECT_STREAM_UNCOUNTED_FACE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_2A_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            (crate::coverage::TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_TERMINAL_CONTROL_04_COUNT)
                .as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_05_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::RESOLVED_OBJECT_STREAM_EXTENDED_LOOP_METADATA_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::RESOLVED_OBJECT_STREAM_CLASS_21_PCURVE_SUFFIX_SCALAR_COUNT.as_str()
        ),
        3
    );
    assert!(result.ir().geometry.pcurves.iter().all(|pcurve| pcurve
        .parameter_range()
        .map(cadmpeg_ir::units::FiniteVector::get)
        == Some([0.0, 1.0])));
    assert!(!crate::test_support::blocks_shape_transfer(result.report()));
    crate::test_support::assert_neutral_valid(result.ir());
}

#[test]
fn decode_float_packed_stream_transfers_a_complete_native_vertex_chain() {
    let stream = b5_closed_triangle_stream_with_native_vertex_chain();
    let graph = crate::test_support::test_b5::parsed_graph(&stream);
    assert!(graph.complete);
    assert_eq!(graph.vertex_incidence_links.len(), 3);
    assert_eq!(graph.parameter_incidences.len(), 3);
    assert_eq!(graph.edges.len(), 3);
    assert_eq!(graph.edge_parameter_incidences.len(), 3);
    crate::test_support::test_b5::assert_native_vertex_chain(
        graph
            .vertices
            .logical_vertices()
            .iter()
            .map(|vertex| (vertex.object_id, vertex.point)),
    );

    let result = CatiaCodec
        .decode(
            &mut Cursor::new(object_main_catpart(&stream)),
            &DecodeOptions::default(),
        )
        .expect("decode complete native vertex chain");
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert!(!crate::test_support::blocks_shape_transfer(result.report()));
    crate::test_support::assert_neutral_valid(result.ir());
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
fn decode_does_not_transfer_a_loop_with_multiple_face_owners() {
    let mut stream = b5_closed_triangle_stream();
    let mut face_payload = vec![0x82];
    face_payload.extend_from_slice(&b5_object_ref(100));
    face_payload.extend_from_slice(&b5_object_ref(400));
    face_payload.push(0x03);
    append_b5_record(&mut stream, 0x5f, 902, &face_payload);

    let result = CatiaCodec
        .decode(
            &mut Cursor::new(object_main_catpart(&stream)),
            &DecodeOptions::default(),
        )
        .expect("decode duplicate loop-owner stream");

    assert!(result.ir().geometry.bodies.is_empty());
    assert!(result.ir().geometry.faces.is_empty());
    // The face give-ups state the unclosed graph; no note repeats them.
    assert!(result.report().losses.iter().any(|loss| {
        cadmpeg_ir::unknown::part::gives_up(&loss.code)
            && loss.message.contains("topology.b5-graph-unclosed")
    }));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::TopologyB5GraphUnclosed.kind()));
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
