// SPDX-License-Identifier: Apache-2.0
//! Emitted entity record tests.

use super::refs;
use crate::test_support::emitted_records::assert_bare_attribute_slot_counts_use_flo_only;

#[test]
fn prefixed_entity_refs_end_at_the_zero_terminator() {
    let mut bytes = Vec::new();
    for reference in 2_u16..=8 {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_be_bytes());
    }
    bytes.push(0);

    assert_eq!(refs(&bytes, 0, 6, true), Some(((2_u32..=8).collect(), 22)));
}

#[test]
fn parasolid_entity_references_decode_bare_slots() {
    let bytes = [0_u8; 12];
    assert_eq!(
        refs(&bytes, 0, 6, false).map(|(values, _)| values.len()),
        Some(6)
    );
}

#[test]
fn bare_attribute_slot_counts_use_flo_only() {
    assert_bare_attribute_slot_counts_use_flo_only();
}

#[test]
fn attribute_nodes_give_entity_records_with_their_references() {
    use crate::test_support::sequence::{
        sequence_of,
        F::{Pointers, I, P},
    };
    use crate::xt::emitted::topology::nodes::sequence;
    let attribute = |node_id, fields: Vec<u16>| {
        vec![
            I(node_id),
            P(4),
            P(20),
            P(1),
            P(1),
            P(1),
            P(1),
            Pointers(fields),
        ]
    };
    let (payload, body_offset) = sequence_of(&[
        (81, 6, attribute(9, vec![7])),
        (81, 8, attribute(0, vec![7])),
        (81, 10, attribute(9, Vec::new())),
        (81, 12, attribute(9, vec![1; 33])),
    ]);
    let records = sequence(&payload).unwrap();
    let entities = super::NodeEntities::from_nodes(&records, body_offset)
        .unwrap()
        .0;
    assert_eq!(entities.len(), 1);
    let entity = &entities[0];
    assert_eq!((entity.attr, entity.seq, entity.disc), (6, 9, 4));
    assert_eq!(entity.refs, vec![20, 1, 1, 1, 1, 7]);
    let first = records.nodes().next().unwrap();
    assert_eq!(entity.end, first.range().end - body_offset);
}
