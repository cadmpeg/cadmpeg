// SPDX-License-Identifier: Apache-2.0

use super::AllocationJournal;
use crate::wire::bytes::{AllocationReference, AllocationReferenceEncoding};
use crate::wire::records::{consolidated_records, consolidated_records_in_range_sources};

fn child(value: u32) -> AllocationReference {
    AllocationReference {
        value,
        encoding: AllocationReferenceEncoding::OwnedChild,
    }
}

fn backward(value: u32) -> AllocationReference {
    AllocationReference {
        value,
        encoding: AllocationReferenceEncoding::BackwardDistance,
    }
}

fn frame(class: u8, increment: u8) -> [u8; 5] {
    [0xb2, 0x03, class, 0, increment * 4 + 1]
}

#[test]
fn allocation_addresses_include_each_frames_compact_increment() {
    let mut data = frame(0x27, 63).to_vec();
    data.extend_from_slice(&[0xb3, 0x13, 0x18, 0, 0x04, 64]);
    data.extend_from_slice(&[0xb4, 0x83, 0x25, 0, 0x08, 0, 1]);
    let records = consolidated_records(&data);
    let journal = AllocationJournal::new(&records);
    assert_eq!(journal.address(0), Some(63));
    assert_eq!(journal.address(1), Some(127));
    assert_eq!(journal.address(2), Some(383));
    assert_eq!(journal.absolute_address(2), Some(383));
    assert_eq!(journal.resolve_address(2, 127), Some(&records[1]));
    assert_eq!(journal.resolve_weighted_distance(2, 256), Some(&records[1]));
    assert_eq!(journal.resolve_weighted_distance(1, 64), Some(&records[0]));
    assert!(journal.resolve_weighted_distance(2, u32::MAX).is_none());
    assert_eq!(journal.index(0, records[1].source_range().start), Some(1));
    assert!(journal.index(1, records[1].source_range().start).is_none());
}

#[test]
fn allocation_references_count_addresses() {
    // The addresses are 1, 3, 6.
    let data = [frame(0x27, 1), frame(0x18, 2), frame(0x25, 3)].concat();
    let records = consolidated_records(&data);
    let journal = AllocationJournal::new(&records);
    assert!(journal.resolve_reference(0, child(0)).is_none());
    assert_eq!(journal.resolve_reference(0, child(1)), Some(&records[1]));
    assert_eq!(journal.resolve_reference(0, child(4)), Some(&records[2]));
    assert!(journal.resolve_reference(2, backward(1)).is_none());
    assert_eq!(journal.resolve_reference(2, backward(3)), Some(&records[1]));
    assert_eq!(journal.resolve_reference(2, backward(5)), Some(&records[0]));
    for encoding in [
        AllocationReferenceEncoding::TaggedU8,
        AllocationReferenceEncoding::TaggedU16,
        AllocationReferenceEncoding::TaggedU24,
    ] {
        let forward = AllocationReference { value: 4, encoding };
        assert_eq!(journal.resolve_reference(0, forward), Some(&records[2]));
    }
    let selector = AllocationReference {
        value: 1,
        encoding: AllocationReferenceEncoding::Selector2,
    };
    assert!(journal.resolve_reference(0, selector).is_none());
    assert!(journal.resolve_reference(2, child(0)).is_none());
    assert!(journal.resolve_reference(0, child(u32::MAX)).is_none());
    assert!(journal.resolve_reference(0, backward(2)).is_none());
}

#[test]
fn allocation_sources_and_logical_gaps_bound_every_reference() {
    let first = frame(0x27, 1);
    let second = frame(0x18, 1);
    let data = [first, second].concat();
    let boundary = first.len();
    let records = consolidated_records_in_range_sources(
        &data,
        [
            std::iter::once(0..boundary),
            std::iter::once(boundary..data.len()),
        ],
    );
    let journal = AllocationJournal::new(&records);
    assert_eq!(journal.address(0), Some(1));
    assert_eq!(journal.address(1), Some(1));
    assert_eq!(journal.resolve_address(1, 1), Some(&records[1]));
    assert!(journal.resolve_reference(0, child(0)).is_none());
    assert!(journal.resolve_reference(1, backward(1)).is_none());
    assert!(journal.resolve_weighted_distance(1, 1).is_none());
    assert_eq!(journal.absolute_address(0), Some(1));
    assert_eq!(journal.absolute_address(1), Some(1));

    let mut gap = first.to_vec();
    gap.push(0);
    gap.extend_from_slice(&second);
    let records = consolidated_records(&gap);
    let journal = AllocationJournal::new(&records);
    assert_eq!(records.len(), 2);
    assert!(journal.resolve_reference(0, child(0)).is_none());
    assert!(journal.resolve_reference(1, backward(1)).is_none());
    assert!(journal.resolve_weighted_distance(1, 1).is_none());
    assert_eq!(journal.absolute_address(0), Some(1));
    assert!(journal.absolute_address(1).is_none());
}

#[test]
fn allocation_duplicate_source_positions_withhold_both_indices() {
    let data = frame(0x18, 1);
    let records = consolidated_records(&data);
    let duplicate = [records[0].clone(), records[0].clone()];
    let journal = AllocationJournal::new(&duplicate);
    assert!(journal.index(0, records[0].source_range().start).is_none());
    assert!(journal.address(0).is_none());
    assert!(journal.address(1).is_none());
}

#[test]
fn allocation_physical_extents_preserve_one_logical_address_scope() {
    let data = [frame(0x27, 1), frame(0x18, 2), frame(0x25, 3)].concat();
    let split = frame(0x27, 1).len() + 2;
    let records = consolidated_records_in_range_sources(&data, [vec![0..split, split..data.len()]]);
    let journal = AllocationJournal::new(&records);
    assert_eq!(records.len(), 3);
    assert_eq!(journal.address(2), Some(6));
    assert_eq!(journal.resolve_weighted_distance(2, 3), Some(&records[1]));
}

#[test]
fn allocation_zero_increments_leave_duplicate_addresses_ambiguous() {
    let data = [frame(0x27, 1), frame(0x18, 0), frame(0x25, 2)].concat();
    let records = consolidated_records(&data);
    let journal = AllocationJournal::new(&records);
    assert!(journal.address(0).is_none());
    assert!(journal.address(1).is_none());
    assert_eq!(journal.address(2), Some(3));
    assert!(journal.resolve_address(2, 1).is_none());
    assert!(journal.resolve_weighted_distance(2, 2).is_none());
    assert_eq!(journal.resolve_reference(0, child(1)), Some(&records[2]));
}

#[test]
fn allocation_invalid_compact_headers_preserve_the_known_prefix() {
    let mut data = frame(0x27, 1).to_vec();
    data.extend_from_slice(&[0xb2, 0x03, 0x18, 0, 0x02]);
    data.extend_from_slice(&frame(0x25, 2));
    let records = consolidated_records(&data);
    let journal = AllocationJournal::new(&records);
    assert_eq!(records.len(), 3);
    assert_eq!(journal.address(0), Some(1));
    assert_eq!(journal.absolute_address(0), Some(1));
    assert_eq!(journal.resolve_address(0, 1), Some(&records[0]));
    for i in 1..records.len() {
        assert!(journal.address(i).is_none());
        assert!(journal.resolve_address(i, 1).is_none());
    }
    assert!(journal.resolve_reference(0, child(0)).is_none());
    assert_eq!(journal.resolve_reference(1, child(0)), Some(&records[2]));
    assert_eq!(journal.resolve_reference(2, backward(1)), Some(&records[1]));
}

#[test]
fn allocation_with_sources_bridges_skipped_width4_flag13_frames() {
    let first = frame(0x27, 1);
    // A width-4 Flag13 allocation frame (`b5 13 5b`, payload_len=0, compact 3-byte
    // operand `0x0c 0x00 0x01 0x00` => increment 256) omitted between `first` and `second`.
    let skipped_flag13 = [0xb5u8, 0x13, 0x5b, 0x00, 0x0c, 0x00, 0x01, 0x00];
    let second = frame(0x25, 2);
    let data = [
        first.as_slice(),
        skipped_flag13.as_slice(),
        second.as_slice(),
    ]
    .concat();
    let sources = vec![vec![crate::wire::records::SourceExtent::whole(&data)]];
    let all_records =
        consolidated_records_in_range_sources(&data, [std::iter::once(0..data.len())]);
    let records = vec![
        all_records.first().expect("first record").clone(),
        all_records.last().expect("second record").clone(),
    ];
    assert!(records[1].source_range().start > records[0].source_range().end);

    // Without source gap bridging, the logical gap starts a new run and breaks
    // absolute address continuity across the gap.
    let unbridged = AllocationJournal::new(&records);
    assert_eq!(unbridged.absolute_address(0), Some(1));
    assert!(unbridged.absolute_address(1).is_none());
    assert!(unbridged.resolve_weighted_distance(1, 258).is_none());

    // With source bytes, the skipped width-4 frame increment is accumulated cleanly.
    let bridged = AllocationJournal::with_sources(&data, &sources, &records);
    assert_eq!(bridged.absolute_address(0), Some(1));
    assert_eq!(bridged.absolute_address(1), Some(259));
    assert_eq!(bridged.resolve_weighted_distance(1, 258), Some(&records[0]));
}

#[test]
fn allocation_signed_negative_header_deltas_track_backward_addresses() {
    // Tokens: +10 (0x29), -1 (0x03), +5 (0x15), -3 (0x0b)
    // Addresses: 10, 9, 14, 11
    let mut data = Vec::new();
    for (class, tok) in [(0x27u8, 0x29u8), (0x18, 0x03), (0x24, 0x15), (0x5d, 0x0b)] {
        data.extend_from_slice(&[0xb2, 0x03, class, 0x01, tok, 0x00]);
    }
    let records = consolidated_records_in_range_sources(&data, [std::iter::once(0..data.len())]);
    assert_eq!(records.len(), 4);
    let journal = AllocationJournal::new(&records);
    assert_eq!(journal.address(0), Some(10));
    assert_eq!(journal.address(1), Some(9));
    assert_eq!(journal.address(2), Some(14));
    assert_eq!(journal.address(3), Some(11));
    assert_eq!(journal.resolve_weighted_distance(3, 1), Some(&records[0]));
    assert_eq!(journal.resolve_address(1, 14), Some(&records[2]));
}
