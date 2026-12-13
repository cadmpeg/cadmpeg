// SPDX-License-Identifier: Apache-2.0
//! Emitted entity record tests.

use super::{attribute_slot_count, refs, scan_entities};

fn pointer(out: &mut Vec<u8>, value: u16) {
    crate::pointer::write(out, u32::from(value)).unwrap();
}

fn bare_entity_slots(attr: u16, seq: u32, disc: u16, flo: u8, refs: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0, 0x51];
    bytes.extend_from_slice(&u32::from(flo).to_be_bytes());
    pointer(&mut bytes, attr);
    bytes.extend_from_slice(&seq.to_be_bytes());
    pointer(&mut bytes, disc);
    for reference in refs {
        pointer(&mut bytes, *reference);
    }
    bytes
}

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
    let seven = bare_entity_slots(700, 1, 0x9999, 2, &[2, 3, 4, 5, 6, 7, 8]);
    let nine = bare_entity_slots(701, 2, 0x1a, 4, &[9, 10, 11, 12, 13, 14, 15, 16, 17]);
    let terminal = bare_entity_slots(702, 3, 0x06, 2, &[18, 19, 1, 1, 1, 1, 1]);
    let ten = bare_entity_slots(703, 4, 0x1c, 5, &[20, 21, 22, 1, 1, 23, 1, 1, 1, 1]);
    let mut bytes = seven.clone();
    bytes.extend_from_slice(&nine);
    bytes.extend_from_slice(&terminal);
    bytes.extend_from_slice(&ten);
    bytes.extend([0; 16]);

    let records = scan_entities(&bytes, false);
    assert_eq!(records.len(), 4);
    assert_eq!(records[0].refs.len(), 7);
    assert_eq!(records[0].end, seven.len());
    assert_eq!(records[1].refs.len(), 9);
    assert_eq!(records[1].end, seven.len() + nine.len());
    assert_eq!(records[2].refs, [18, 19, 1, 1, 1, 1, 1]);
    assert_eq!(records[2].end, seven.len() + nine.len() + terminal.len());
    assert_eq!(records[3].refs, [20, 21, 22, 1, 1, 23, 1, 1, 1, 1]);
    assert_eq!(
        records[3].end,
        seven.len() + nine.len() + terminal.len() + ten.len()
    );
    assert_eq!(attribute_slot_count(1), Some(6));
    assert_eq!(attribute_slot_count(3), Some(8));
    assert_eq!(attribute_slot_count(5), Some(10));
    assert_eq!(attribute_slot_count(0), None);
}

#[test]
fn attribute_nodes_give_entity_records_with_their_references() {
    use crate::test_support::parasolid::sequence::{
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
