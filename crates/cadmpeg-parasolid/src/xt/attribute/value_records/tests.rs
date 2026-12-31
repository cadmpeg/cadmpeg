// SPDX-License-Identifier: Apache-2.0

use crate::test_support::encoded_xmt;
use crate::test_support::transmit::counted_node;

#[test]
fn unowned_value_candidates_cannot_hide_referenced_values() {
    crate::test_support::with_decode_context(|_ctx| {
        let mut bytes = vec![0, 0x52];
        bytes.extend_from_slice(&4u32.to_be_bytes());
        bytes.extend_from_slice(&999u16.to_be_bytes());
        let value_offset = bytes.len();
        bytes.extend_from_slice(&[0, 0x52]);
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&101u16.to_be_bytes());
        bytes.extend_from_slice(&681u32.to_be_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&[0, 0x51]);
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&50u16.to_be_bytes());
        bytes.extend_from_slice(&2u32.to_be_bytes());
        bytes.extend_from_slice(&202u16.to_be_bytes());
        for reference in [2u16, 1, 1, 1, 1, 101] {
            bytes.extend_from_slice(&reference.to_be_bytes());
        }

        let offsets = crate::xt::attribute::referenced_value_record_offsets(&bytes);
        assert_eq!(offsets, [value_offset]);
        let records = super::entity_value_records_at(&bytes, offsets)
            .unwrap()
            .integers;
        assert_eq!(records.len(), 1);
        assert_eq!(u32::from(records[0].xmt), 101);
        assert_eq!(records[0].value.as_slice(), [681]);

        let references = [999, 101].into_iter().collect();
        let candidates = super::value_record_candidates(&bytes, &references);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates.get(&999).unwrap(), &[0]);
        assert!(!candidates.contains_key(&101));
    });
}

#[test]
fn parasolid_entity_54_strings_end_at_their_length_before_a_zero_byte() {
    let mut bytes = vec![0xaa, 0x00, 0x54];
    bytes.extend_from_slice(&8u32.to_be_bytes());
    bytes.extend_from_slice(&17u16.to_be_bytes());
    bytes.extend_from_slice(b"deadbeef\0");
    bytes.extend_from_slice(&[0xbb, 0x00, 0x54, 0, 0, 0, 3, 0, 18, b'a', b'b', b'c', 1]);

    let records = super::entity_value_records(&bytes).unwrap().strings;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].offset, 1);
    assert_eq!(records[0].byte_len, 16);
    assert_eq!(u32::from(records[0].xmt), 17);
    assert_eq!(records[0].value.as_str(), "deadbeef");
    assert_eq!(
        super::entity_54_string_record_at(&bytes, 1),
        Some(records[0].clone())
    );
    assert!(super::entity_54_string_record_at(&bytes, bytes.len() - 12).is_none());

    let minimum = [0, 0x54, 0, 0, 0, 1, 0, 2, b'a', 0];
    assert_eq!(
        super::entity_value_records(&minimum).unwrap().strings[0]
            .value
            .as_str(),
        "a"
    );
}

#[test]
fn parasolid_entity_value_records_dispatches_all_value_families() {
    crate::test_support::with_decode_context(|_ctx| {
        let vector_record = |tag: u8, xmt: u16, vectors: &[[f64; 3]]| {
            let mut bytes = vec![0x00, tag];
            bytes.extend_from_slice(
                &u32::try_from(vectors.len())
                    .expect("test vector count fits u32")
                    .to_be_bytes(),
            );
            bytes.extend_from_slice(&xmt.to_be_bytes());
            for vector in vectors {
                for component in vector {
                    bytes.extend_from_slice(&component.to_be_bytes());
                }
            }
            bytes
        };
        let vectors = [[1.0, 2.0, 3.0]];
        let mut bytes = Vec::new();

        let mut integers = vec![0x00, 0x52];
        integers.extend_from_slice(&2u32.to_be_bytes());
        integers.extend_from_slice(&10u16.to_be_bytes());
        integers.extend_from_slice(&3u32.to_be_bytes());
        integers.extend_from_slice(&u32::MAX.to_be_bytes());
        bytes.extend(integers);

        let mut doubles = vec![0x00, 0x53];
        doubles.extend_from_slice(&1u32.to_be_bytes());
        doubles.extend_from_slice(&11u16.to_be_bytes());
        doubles.extend_from_slice(&0.25f64.to_be_bytes());
        bytes.extend(doubles);

        let mut string = vec![0x00, 0x54];
        string.extend_from_slice(&5u32.to_be_bytes());
        string.extend_from_slice(&12u16.to_be_bytes());
        string.extend_from_slice(b"label");
        string.push(0);
        bytes.extend(string);
        bytes.extend(vector_record(0x55, 13, &vectors));
        bytes.extend(vector_record(0x56, 14, &vectors));
        bytes.extend(vector_record(0x57, 15, &[vectors[0], [4.0, 5.0, 6.0]]));

        let mut tags = vec![0x00, 0x58];
        tags.extend_from_slice(&1u32.to_be_bytes());
        tags.extend_from_slice(&16u16.to_be_bytes());
        tags.extend_from_slice(&17u16.to_be_bytes());
        bytes.extend(tags);
        bytes.extend(vector_record(0x59, 17, &vectors));

        let mut unicode = vec![0x00, 0x62];
        unicode.extend_from_slice(&2u32.to_be_bytes());
        unicode.extend_from_slice(&18u16.to_be_bytes());
        unicode.extend_from_slice(&(u16::from(b'N')).to_be_bytes());
        unicode.extend_from_slice(&(u16::from(b'X')).to_be_bytes());
        bytes.extend(unicode);

        let records = super::entity_value_records(&bytes).unwrap();
        assert_eq!(records.integers.len(), 1);
        assert_eq!(records.doubles.len(), 1);
        assert_eq!(records.strings.len(), 1);
        assert_eq!(records.points.len(), 1);
        assert_eq!(records.vectors.len(), 1);
        assert_eq!(records.axes.len(), 1);
        assert_eq!(records.tags.len(), 1);
        assert_eq!(records.directions.len(), 1);
        assert_eq!(records.unicode.len(), 1);
        assert_eq!(records.integers[0].value.as_slice(), [3, u32::MAX]);
        assert_eq!(records.doubles[0].value.raw_values(), [0.25]);
        assert_eq!(records.strings[0].value.as_str(), "label");
        assert_eq!(records.axes[0].value.as_slice().len(), 1);
        assert_eq!(records.tags[0].value.as_slice(), [17]);
        assert_eq!(records.unicode[0].value.as_str(), "NX");

        let references = (10..=18).collect();
        let candidates = super::value_record_candidates(&bytes, &references);
        assert_eq!(candidates.len(), 9);
        assert!(candidates.values().all(|positions| positions.len() == 1));
        let selected =
            super::entity_value_records_at(&bytes, candidates.into_values().flatten()).unwrap();
        assert_eq!(selected.integers, records.integers);
        assert_eq!(selected.doubles, records.doubles);
        assert_eq!(selected.strings, records.strings);
        assert_eq!(selected.points, records.points);
        assert_eq!(selected.vectors, records.vectors);
        assert_eq!(selected.axes, records.axes);
        assert_eq!(selected.tags, records.tags);
        assert_eq!(selected.directions, records.directions);
        assert_eq!(selected.unicode, records.unicode);
    });
}

#[test]
fn parasolid_value_scan_does_not_admit_nested_counted_candidates() {
    let mut outer = vec![0x00, 0x52];
    outer.extend_from_slice(&4u32.to_be_bytes());
    outer.extend_from_slice(&10u16.to_be_bytes());
    outer.extend_from_slice(&[0x00, 0x53]);
    outer.extend_from_slice(&1u32.to_be_bytes());
    outer.extend_from_slice(&20u16.to_be_bytes());
    outer.extend_from_slice(&0.25f64.to_be_bytes());

    let records = super::entity_value_records(&outer).unwrap();
    assert_eq!(records.integers.len(), 1);
    assert_eq!(u32::from(records.integers[0].xmt), 10);
    assert_eq!(records.integers[0].value.as_slice().len(), 4);
    assert!(records.doubles.is_empty());
}

fn tag_record(xmt: u32, count: u32, values: &[u32]) -> Vec<u8> {
    let payload: Vec<u8> = values.iter().copied().flat_map(encoded_xmt).collect();
    counted_node(0x58, count, xmt, &payload)
}

#[test]
fn a_tag_record_ends_after_its_last_reference() {
    for values in [&[7, 9][..], &[40_000][..], &[7, 40_000, 1][..]] {
        let count = u32::try_from(values.len()).unwrap();
        let mut bytes = tag_record(16, count, values);
        let end = bytes.len();
        bytes.extend(counted_node(0x52, 1, 17, &681_u32.to_be_bytes()));

        let records = super::entity_value_records(&bytes).unwrap();
        assert_eq!(records.tags.len(), 1);
        assert_eq!(records.tags[0].byte_len, end);
        assert_eq!(records.tags[0].value.as_slice(), values);
        assert_eq!(records.integers.len(), 1);
        assert_eq!(records.integers[0].offset, end);

        let candidates = super::value_record_candidates(&bytes, &[16, 17].into());
        assert_eq!(candidates.get(&16).unwrap(), &[0]);
        assert_eq!(candidates.get(&17).unwrap(), &[end]);
    }
}

#[test]
fn a_tag_record_with_a_missing_reference_does_not_frame() {
    for bytes in [
        tag_record(16, 3, &[7, 9]),
        tag_record(16, u32::MAX, &[7, 9]),
        tag_record(16, 2, &[7, 0]),
    ] {
        assert!(super::value_record_frame_at(&bytes, 0).is_none());
    }
    let mut cut = tag_record(16, 2, &[7, 40_000]);
    cut.pop();
    assert!(super::value_record_frame_at(&cut, 0).is_none());
}

#[test]
fn counted_value_frames_require_nonempty_payloads() {
    for tag in [0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x62] {
        let bytes = [0, tag, 0, 0, 0, 0, 0, 17, 0];
        assert!(super::value_record_frame_at(&bytes, 0).is_none());
    }
}

#[test]
fn char_values_accept_non_ascii_printable_bytes_and_reject_control_bytes() {
    let char_record = |xmt: u16, payload: &[u8], trailer: u8| {
        let mut bytes = vec![0x00, 0x54];
        bytes.extend_from_slice(&(u32::try_from(payload.len()).unwrap()).to_be_bytes());
        bytes.extend_from_slice(&xmt.to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes.push(trailer);
        bytes
    };

    let non_utf8 = char_record(10, b"A\xf6B", 0);
    let records = super::entity_value_records(&non_utf8).unwrap();
    assert!(records.strings.is_empty());
    assert_eq!(records.raw_strings.len(), 1);
    assert_eq!(u32::from(records.raw_strings[0].xmt), 10);
    assert_eq!(records.raw_strings[0].value, b"A\xf6B");

    let mut shifted = vec![0xaa; 3];
    shifted.extend_from_slice(&non_utf8);
    let records = super::entity_value_records(&shifted).unwrap();
    assert_eq!(records.raw_strings[0].offset, 3);
    assert_eq!(records.raw_strings[0].byte_len, non_utf8.len() - 1);

    let utf8_non_ascii = char_record(11, "L\u{00f6}t".as_bytes(), 0);
    let records = super::entity_value_records(&utf8_non_ascii).unwrap();
    assert!(records.strings.is_empty());
    assert_eq!(records.raw_strings.len(), 1);
    assert_eq!(records.raw_strings[0].value, "L\u{00f6}t".as_bytes());

    let missing_zero = char_record(12, b"A\xf6B", 1);
    assert!(super::entity_value_records(&missing_zero)
        .unwrap()
        .raw_strings
        .is_empty());

    for control in [
        b"A\nB".as_slice(),
        b"A\x7fB".as_slice(),
        b"A\x01\xf6".as_slice(),
    ] {
        let bad = char_record(13, control, 0);
        assert!(super::value_record_frame_at(&bad, 0).is_none());
    }
}

#[test]
fn a_wire_zero_tag_reads_as_the_null_index() {
    let Some(super::ValuePayload::Tags(lane)) = super::value_payload(0x58, &[0, 0, 0, 7]) else {
        panic!("the lane holds whole references");
    };
    assert_eq!(lane.materialize().unwrap().as_slice(), [1, 7]);
}
