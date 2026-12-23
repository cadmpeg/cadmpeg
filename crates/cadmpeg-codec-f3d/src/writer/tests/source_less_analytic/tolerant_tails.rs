// SPDX-License-Identifier: Apache-2.0
//! Tolerant edge and vertex tails through a write and decode cycle.

use std::io::Cursor;

use cadmpeg_asm::brep::records::{EvaluatedToleranceSlot, TolerantVertexTail};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::ids::VertexId;

use super::finite_tolerance_pair;
use crate::test_support::native_fixture::{f3d_native, f3d_native_mut, TestEncode};
use crate::test_support::round_trip::{decode_smbh, into_source_less};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

/// A tail of `vertex` with unset leading tolerances.
fn vertex_tail(vertex: VertexId, evaluated_slot: EvaluatedToleranceSlot) -> TolerantVertexTail {
    TolerantVertexTail {
        source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
            crate::ids::ID_FORMAT,
        ),
        vertex,
        record_index: 0,
        leading_tolerances: finite_tolerance_pair([-1.0, -1.0]),
        evaluated_slot,
    }
}

/// Writes the generated triangle with a vertex tail of `evaluated_slot` and no
/// neutral tolerance, decodes it, asserts that the vertex of the tail keeps no
/// tolerance, and returns the decoded tail.
#[track_caller]
fn round_trip_without_tolerance(
    evaluated_slot: EvaluatedToleranceSlot,
    encode_context: &str,
    decode_context: &str,
) -> TolerantVertexTail {
    let mut source_less = into_source_less(decode_smbh(
        &synthetic_geometry_smbh(),
        "generated planar triangle decode",
    ));
    let tolerant_vertex = source_less.geometry.vertices[0].id.clone();
    assert_eq!(source_less.geometry.vertices[0].tolerance, None);
    f3d_native_mut(&mut source_less).tolerant_vertex_tails =
        vec![vertex_tail(tolerant_vertex, evaluated_slot)];
    let mut encoded = Vec::new();
    F3dCodec
        .encode(&source_less, &mut encoded)
        .expect(encode_context);
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect(decode_context);
    let vertex = round_trip
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| {
            f3d_native(round_trip.ir())
                .tolerant_vertex_tails
                .iter()
                .any(|tail| tail.vertex == vertex.id)
        })
        .expect("tolerant vertex survives");
    assert_eq!(vertex.tolerance, None);
    f3d_native(round_trip.ir()).tolerant_vertex_tails[0].clone()
}

#[test]
fn tolerant_edge_and_vertex_tails_round_trip_all_trailing_forms() {
    // The tedge tail carries the serializer revision stamp, then a trailing
    // LONG present only in newer streams and taking the values 0, 1, and 2.
    // The tvertex trailing LONG shares the gate and the value set. Each form
    // must survive a write/decode cycle byte-for-byte.
    for (edge_trailing, vertex_trailing) in [
        (Some(0), Some(0)),
        (Some(1), Some(1)),
        (Some(2), Some(2)),
        (None, None),
    ] {
        let mut source_less = into_source_less(decode_smbh(
            &synthetic_geometry_smbh(),
            "generated planar triangle decode",
        ));
        source_less.geometry.vertices[0].tolerance = Some(
            cadmpeg_ir::scalar::PositiveLength::new(0.025).expect("positive finite tolerance"),
        );
        source_less.geometry.edges[0].tolerance = Some(
            cadmpeg_ir::scalar::PositiveLength::new(0.035).expect("positive finite tolerance"),
        );
        let tolerant_vertex = source_less.geometry.vertices[0].id.clone();
        let tolerant_edge = source_less.geometry.edges[0].id.clone();
        {
            let mut native = f3d_native_mut(&mut source_less);
            native.tolerant_vertex_tails = vec![vertex_tail(
                tolerant_vertex,
                EvaluatedToleranceSlot::Evaluated {
                    trailing: vertex_trailing,
                },
            )];
            native.tolerant_edge_tails = vec![cadmpeg_asm::brep::records::TolerantEdgeTail {
                source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                    crate::ids::ID_FORMAT,
                ),
                edge: tolerant_edge,
                record_index: 0,
                entity_revision: 22800,
                trailing_field: edge_trailing,
            }];
        }
        let mut encoded = Vec::new();
        F3dCodec
            .encode(&source_less, &mut encoded)
            .expect("tolerant tail encode");
        let round_trip = F3dCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .expect("tolerant tail round trip");
        assert_eq!(
            f3d_native(round_trip.ir()).tolerant_edge_tails[0].entity_revision,
            22800
        );
        assert_eq!(
            f3d_native(round_trip.ir()).tolerant_edge_tails[0].trailing_field,
            edge_trailing
        );
        assert_eq!(
            f3d_native(round_trip.ir()).tolerant_vertex_tails[0]
                .evaluated_slot
                .trailing(),
            vertex_trailing
        );
    }
}

#[test]
fn an_unset_tolerant_vertex_sentinel_round_trips_without_a_neutral_tolerance() {
    // The `-1` unset evaluated slot is a marker rather than a length: the
    // neutral vertex carries no tolerance, the native tail keeps the unset
    // fact, and generation writes the sentinel back into a tvertex record.
    let tail = round_trip_without_tolerance(
        EvaluatedToleranceSlot::Unset { trailing: Some(0) },
        "unset tolerant vertex encode",
        "unset tolerant vertex round trip",
    );
    assert_eq!(
        tail.evaluated_slot,
        EvaluatedToleranceSlot::Unset { trailing: Some(0) }
    );
    assert_eq!(
        tail.leading_tolerances
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        [-1.0, -1.0]
    );
}

#[test]
fn an_absent_tolerant_vertex_slot_round_trips_without_a_neutral_tolerance() {
    // A tvertex record that ends before the evaluated slot has no neutral
    // tolerance; the native tail keeps the absent fact and generation writes
    // only the leading slots back.
    let tail = round_trip_without_tolerance(
        EvaluatedToleranceSlot::Absent {},
        "absent tolerant vertex encode",
        "absent tolerant vertex round trip",
    );
    assert_eq!(tail.evaluated_slot, EvaluatedToleranceSlot::Absent {});
    assert_eq!(tail.evaluated_slot.trailing(), None);
    assert_eq!(
        tail.leading_tolerances
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        [-1.0, -1.0]
    );
}
