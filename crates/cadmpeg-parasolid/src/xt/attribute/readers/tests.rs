// SPDX-License-Identifier: Apache-2.0
//! Type-81 record scan tests.

use super::{entity_51_header_at, entity_51_records, scanned_entity_51};
use crate::test_support::transmit::{counted_node, transmit_header_of};

/// A type-81 record with one trailing reference for each reference after the
/// fifth. `prefix` is the byte before each reference and at the end.
fn record(xmt: u32, sequence: u32, definition: u32, references: &[u32], prefix: bool) -> Vec<u8> {
    let mut bytes = vec![0, 0x51];
    let flags = u32::try_from(references.len() - 5).expect("test reference count");
    bytes.extend(flags.to_be_bytes());
    crate::pointer::write(&mut bytes, xmt).expect("test identity");
    bytes.extend(sequence.to_be_bytes());
    crate::pointer::write(&mut bytes, definition).expect("test identity");
    for reference in references {
        if prefix {
            bytes.push(1);
        }
        crate::pointer::write(&mut bytes, *reference).expect("test reference");
    }
    if prefix {
        bytes.push(0);
    }
    bytes
}

#[test]
fn the_reference_lane_of_a_record_follows_its_count_alone() {
    let lanes: [(u32, &[u32]); 4] = [
        (0x9999, &[2, 3, 4, 5, 6, 7, 8]),
        (0x1a, &[9, 10, 11, 12, 13, 14, 15, 16, 17]),
        (0x06, &[18, 19, 1, 1, 1, 1, 1]),
        (0x1c, &[20, 21, 22, 1, 1, 23, 1, 1, 1, 1]),
    ];
    let mut bytes = Vec::new();
    let mut ends = Vec::new();
    for ((definition, references), xmt) in lanes.into_iter().zip(700..) {
        bytes.extend(record(xmt, xmt, definition, references, false));
        ends.push(bytes.len());
    }
    bytes.extend([0; 16]);

    let records = entity_51_records(&bytes);
    assert_eq!(records.len(), lanes.len());
    for ((record, (definition, references)), end) in records.iter().zip(lanes).zip(ends) {
        assert_eq!(record.definition_xmt, definition);
        assert!(record.references().eq(references.iter().copied()));
        assert_eq!(record.offset + record.byte_len, end);
    }
}

#[test]
fn a_prefixed_reference_lane_ends_after_its_zero_byte() {
    let references = [2, 3, 4, 5, 6, 7, 8];
    let bytes = record(700, 4, 16, &references, true);

    let records = entity_51_records(&bytes);
    assert_eq!(records.len(), 1);
    assert!(records[0].references().eq(references));
    assert_eq!(records[0].byte_len, bytes.len());
}

#[test]
fn a_plain_reference_lane_with_a_high_byte_of_one_can_end_the_stream() {
    let references = [0x014d, 1, 1, 1, 1, 1, 0x012c];
    let bytes = record(700, 4, 16, &references, false);

    let records = entity_51_records(&bytes);
    assert_eq!(records.len(), 1);
    assert!(records[0].references().eq(references));
}

#[test]
fn a_plain_reference_lane_with_a_high_byte_of_one_can_precede_a_record() {
    // The prefixed form of the first lane meets the pointer `86 01 92 00`,
    // whose quotient is negative. The prefixed form of the second lane reads
    // to its end, inside the next record.
    let lanes: [&[u32]; 2] = [
        &[353, 1, 395, 390, 402, 1, 1, 403, 404],
        &[333, 1, 1, 304, 1, 300],
    ];
    let values = [
        counted_node(0x52, 1, 300, &7_u32.to_be_bytes()),
        counted_node(0x53, 1, 300, &0.25_f64.to_be_bytes()),
        vec![0, 1, 0, 1],
    ];
    for references in lanes {
        for next in &values {
            let mut bytes = record(397, 551, 30, references, false);
            let end = bytes.len();
            bytes.extend(next);

            let scan = scanned_entity_51(&bytes);
            let [read] = scan.records.as_slice() else {
                panic!("one record: {:?}", scan.records);
            };
            assert!(read.references().eq(references.iter().copied()));
            assert_eq!(read.byte_len, end);
            assert!(scan.refused.is_empty());
        }
    }
}

#[test]
fn the_transmit_description_selects_the_form_of_a_lane_that_fits_both() {
    let references = [333, 1, 1, 304, 1, 300];
    let payload = [1_u32, 2, 3, 4, 5].map(u32::to_be_bytes).concat();
    for (description, owner) in [
        (&b": TRANSMIT FILE (partition) attributes"[..], 333),
        (&b": TRANSMIT FILE created by a modeller"[..], 333),
        (&b": TRANSMIT FILE (deltas) attributes"[..], 0x4d00),
    ] {
        let mut bytes = transmit_header_of(description, b"SCH_999_13006", None);
        bytes.extend(record(700, 4, 16, &references, false));
        // Both ends are at the bytes `00 52`: the tag, and the identity.
        bytes.extend(counted_node(0x52, 5, 0x52, &payload));

        let records = entity_51_records(&bytes);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].leading_references[0], owner);
    }
}

#[test]
fn a_scanned_header_without_fields_states_its_owner() {
    let header = |owner: u32| {
        let bytes = record(700, 4, 16, &[owner, 1, 1, 1, 1], false);
        entity_51_header_at(&bytes, 0).map(|header| header.reference_count)
    };
    assert_eq!(header(300), Some(5));
    assert_eq!(header(1), None);
    assert_eq!(header(0), None);
}

#[test]
fn a_value_lane_that_holds_a_tag_value_does_not_hide_the_next_record() {
    let payload = [81_u32, 0].map(u32::to_be_bytes).concat();
    let mut bytes = counted_node(0x52, 2, 900, &payload);
    let offset = bytes.len();
    bytes.extend(record(700, 4, 16, &[300, 1, 1, 1, 1, 900], false));

    let scan = scanned_entity_51(&bytes);
    assert_eq!(scan.records.len(), 1);
    assert_eq!(scan.records[0].offset, offset);
    assert!(scan.refused.is_empty());
}

#[test]
fn a_record_that_the_stream_ends_inside_is_refused_with_its_identity() {
    let first = record(700, 4, 16, &[2, 3, 4, 5, 6, 7], false);
    let mut bytes = first.clone();
    bytes.extend(record(0x1_0000, 4, 16, &[2, 3, 4, 5, 6, 7], false));
    bytes.pop();

    let scan = scanned_entity_51(&bytes);
    assert_eq!(scan.records.len(), 1);
    assert_eq!(
        scan.refused
            .iter()
            .map(|(offset, xmt)| (*offset, u32::from(*xmt)))
            .collect::<Vec<_>>(),
        [(first.len(), 0x1_0000)]
    );
}
