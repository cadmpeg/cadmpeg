// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::NO_OPERATIONS;
use crate::feature::tests::test_feature;

#[test]
fn native_patches_share_one_note() {
    let source = test_feature(0, 6, &[]);
    let node = |kind: &str| {
        Node::new(
            &source.identity,
            source.id(),
            0,
            None,
            NodeKind::Feature(kind.to_owned()),
        )
        .expect("node")
    };
    let losses = |nodes: &[Node]| {
        native_losses(Nodes {
            nodes,
            operations: &NO_OPERATIONS,
        })
    };
    let note = losses(&[node(KIND), node(KIND), node("Stitch")]).expect("one note");
    assert_eq!(
        note.code.local_code(),
        "feature.boundary-patch-operands-native"
    );
    assert!(note.message.contains("2 Boundary Patch"), "{note:?}");
    assert!(losses(&[node("Stitch")]).is_none());
}

#[test]
fn simple_closed_loop_checks_cycle_and_uniqueness() {
    let edge = |associative_id, start_vertex, end_vertex| LoopEdge {
        associative_id,
        start_vertex,
        end_vertex,
    };
    assert!(is_simple_closed_loop(&[
        edge(12, 2, 10),
        edge(13, 10, 6),
        edge(14, 6, 11),
        edge(15, 11, 2),
    ]));
    // Open chain.
    assert!(!is_simple_closed_loop(&[
        edge(12, 2, 10),
        edge(13, 10, 6),
        edge(14, 6, 11),
    ]));
    // Duplicate associative id.
    assert!(!is_simple_closed_loop(&[edge(12, 2, 10), edge(12, 10, 2),]));
    // Repeated start vertex (figure-eight).
    assert!(!is_simple_closed_loop(&[
        edge(1, 1, 2),
        edge(2, 2, 1),
        edge(3, 1, 3),
        edge(4, 3, 1),
    ]));
    // Self-loop or single edge.
    assert!(!is_simple_closed_loop(&[edge(1, 1, 1)]));
    assert!(!is_simple_closed_loop(&[]));
}

fn push_content_header(out: &mut Vec<u8>, version: u8) {
    out.extend(7_u32.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(0_u32.to_le_bytes());
    out.extend(0_u32.to_le_bytes());
    if version >= 28 {
        out.extend(0_u32.to_le_bytes());
    }
    out.extend(0x8000_0003_u32.to_le_bytes());
    out.extend(1_u32.to_le_bytes());
    if version >= 23 {
        out.extend((-1_i32).to_le_bytes());
    }
    if version >= 25 {
        out.extend(1_i32.to_le_bytes());
    }
}

fn push_single_stamp_header(out: &mut Vec<u8>, version: u8, stamp: i32) {
    out.extend(7_u32.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(0_u32.to_le_bytes());
    out.extend(0x0080_0200_u32.to_le_bytes());
    if version >= 28 {
        out.extend(0_u32.to_le_bytes());
    }
    out.extend(0x8000_0003_u32.to_le_bytes());
    out.extend(1_u32.to_le_bytes());
    out.extend(stamp.to_le_bytes());
}

fn push_ref_list(out: &mut Vec<u8>, refs: &[u32]) {
    out.extend(2_u16.to_le_bytes());
    out.extend(0x3000_u16.to_le_bytes());
    out.extend(u32::try_from(refs.len()).expect("len").to_le_bytes());
    if !refs.is_empty() {
        out.extend(u32::try_from(refs.len()).expect("len").to_le_bytes());
        out.extend(0_u32.to_le_bytes());
        for reference in refs {
            out.extend(reference.to_le_bytes());
        }
    }
}

fn build_edge_selector(
    version: u8,
    assoc_id: u32,
    entity_type: u32,
    start_vertex: u32,
    end_vertex: u32,
    sketch_ref: u32,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(7_u32.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(0_u32.to_le_bytes());
    out.extend(0_u32.to_le_bytes());
    if version >= 28 {
        out.extend(0_u32.to_le_bytes());
    }
    out.extend(0_u32.to_le_bytes());
    out.extend(assoc_id.to_le_bytes());
    out.extend(entity_type.to_le_bytes());
    out.extend(0_u32.to_le_bytes());
    out.extend(start_vertex.to_le_bytes());
    out.extend(1_u32.to_le_bytes());
    out.extend(0_u32.to_le_bytes());
    out.extend(end_vertex.to_le_bytes());
    out.extend(1_u32.to_le_bytes());
    out.push(1);
    out.extend(sketch_ref.to_le_bytes());
    out
}

#[test]
fn collect_loops_parses_v25_and_v28_and_refuses_malformed() {
    let leak = |bytes: Vec<u8>| -> &'static [u8] { Box::leak(bytes.into_boxed_slice()) };
    let frame = |ordinal: u32, type_id: [u8; 16], data: &'static [u8]| {
        let mut record = crate::records::RseRecordFrame::empty(type_id, ordinal);
        record.payload = View::over_retained(data);
        record
    };
    let build = |version: u8, entity_type: u32, second_sketch: u32, loop_flag: u32, stamp: i32| {
        let mut loop_set = Vec::new();
        push_content_header(&mut loop_set, version);
        push_ref_list(&mut loop_set, &[0x8000_0002]);

        let mut group = Vec::new();
        push_content_header(&mut group, version);
        push_ref_list(&mut group, &[0x8000_0003]);
        group.extend(0x8000_0099_u32.to_le_bytes());

        let mut edge_loop = Vec::new();
        push_content_header(&mut edge_loop, version);
        for flag in [loop_flag, 0] {
            edge_loop.extend(flag.to_le_bytes());
        }
        push_ref_list(&mut edge_loop, &[0x8000_0004, 0x8000_0005]);

        let mut holder_a = Vec::new();
        push_content_header(&mut holder_a, version);
        holder_a.extend(0x8000_0010_u32.to_le_bytes());

        let mut holder_b = Vec::new();
        push_content_header(&mut holder_b, version);
        holder_b.extend(0x8000_0011_u32.to_le_bytes());

        let sel_holder = |wrapper: u32, sketch: u32, selection: u32, stamp: i32| {
            let mut out = Vec::new();
            push_single_stamp_header(&mut out, version, stamp);
            push_ref_list(&mut out, &[wrapper]);
            push_ref_list(&mut out, &[]);
            push_ref_list(&mut out, &[]);
            out.extend(1_u32.to_le_bytes());
            out.extend(0_u32.to_le_bytes());
            out.extend(sketch.to_le_bytes());
            out.extend(selection.to_le_bytes());
            out
        };
        let wrapper = |selector: u32| {
            let mut out = Vec::new();
            out.extend(7_u32.to_le_bytes());
            out.extend(1_u16.to_le_bytes());
            out.extend(0_u32.to_le_bytes());
            out.extend(8_u32.to_le_bytes());
            if version >= 28 {
                out.extend(0_u32.to_le_bytes());
            }
            push_ref_list(&mut out, &[selector]);
            out.extend(0_u32.to_le_bytes());
            out.extend(0x9c6_u32.to_le_bytes());
            out
        };
        let sketch_ref = 0x8000_0020;
        let table = crate::records::RseRecordTable {
            records: vec![
                frame(0, LOOP_SET_TYPE, leak(loop_set)),
                frame(1, CONDITION_GROUP_TYPE, leak(group)),
                frame(2, LOOP_TYPE, leak(edge_loop)),
                frame(3, EDGE_HOLDER_TYPE, leak(holder_a)),
                frame(4, EDGE_HOLDER_TYPE, leak(holder_b)),
                frame(
                    5,
                    SELECTOR_HOLDER_TYPE,
                    leak(sel_holder(0x8000_0008, sketch_ref, 0x8000_0010, stamp)),
                ),
                frame(
                    6,
                    SELECTOR_HOLDER_TYPE,
                    leak(sel_holder(0x8000_0009, second_sketch, 0x8000_0011, 2502)),
                ),
                frame(7, SELECTOR_WRAPPER_TYPE, leak(wrapper(0x8000_000a))),
                frame(8, SELECTOR_WRAPPER_TYPE, leak(wrapper(0x8000_000b))),
                frame(
                    9,
                    EDGE_SELECTOR_TYPE,
                    leak(build_edge_selector(
                        version,
                        12,
                        entity_type,
                        2,
                        10,
                        sketch_ref,
                    )),
                ),
                frame(
                    10,
                    EDGE_SELECTOR_TYPE,
                    leak(build_edge_selector(
                        version,
                        13,
                        CURVE_ENTITY_TYPE,
                        10,
                        2,
                        second_sketch,
                    )),
                ),
            ],
            unread: Vec::new(),
            stream_trailer: View::over_retained(&[]),
        };
        let mut out = HashMap::new();
        collect_loops("seg", version, &table, &mut out);
        out
    };
    for version in [25, 28] {
        let found = build(version, CURVE_ENTITY_TYPE, 0x8000_0020, 0, 2502);
        let loop_data = found.get(&("seg".to_owned(), 0)).expect("loop parsed");
        assert_eq!(loop_data.sketch_ordinal, 0x1f);
        assert_eq!(loop_data.edges.len(), 2);
        // Non-curve entity type, mismatched sketch, nonzero loop flag, and invalid stamp refuse.
        assert!(build(version, 1, 0x8000_0020, 0, 2502).is_empty());
        assert!(build(version, CURVE_ENTITY_TYPE, 0x8000_0021, 0, 2502).is_empty());
        assert!(build(version, CURVE_ENTITY_TYPE, 0x8000_0020, 1, 2502).is_empty());
        assert!(build(version, CURVE_ENTITY_TYPE, 0x8000_0020, 0, -2).is_empty());
    }
}
