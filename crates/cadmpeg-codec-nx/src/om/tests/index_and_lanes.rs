// SPDX-License-Identifier: Apache-2.0
//! Unit and fixture tests for OM wire parsers owned by `om`.

use cadmpeg_core::bytes::find;

use crate::om::indexed_sections;
use crate::om::tests::section_budget;

use crate::om::sections;
use crate::test_support::test_om::indexed_om_section;
use crate::test_support::test_om::size_framed_om_section;
use crate::test_support::test_om::size_framed_om_section_with_record_area;

#[test]
fn om_index_pairs_object_ids_with_bounded_entity_records() {
    let bytes = indexed_om_section();
    let sections = indexed_sections(&bytes, &section_budget());
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].base, 8);
    let records = sections[0].as_fixed().expect("fixed store");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].object_id.0, 0x101);
    assert_eq!(
        cadmpeg_core::decode::index_from_u64(records[0].object_id.1)
            .expect("fixture offset fits usize"),
        sections[0].object_id_table_offset + 8
    );
    assert_eq!(
        records[0].bytes,
        b"\x04\x01\x0eNX 2027.3102\x00hostglobalvariables"
    );
    assert_eq!(records[1].object_id.0, 0x102);
    assert_eq!(
        cadmpeg_core::decode::index_from_u64(records[1].object_id.1)
            .expect("fixture offset fits usize"),
        sections[0].object_id_table_offset + 12
    );
    assert!(sections[0].as_offset_only().is_none());
    assert_eq!(sections[0].fields.len(), 1);
    assert_eq!(sections[0].fields[0].name, "m_target");
    assert_eq!(
        records[1].bytes,
        b"\x04\x36p8_CircularPattern_pattern_Circular_Dir_offset_angle\x00\x04\x05120\x00\x99\x04P(Number [degrees]) p8_CircularPattern_pattern_Circular_Dir_offset_angle: 120; \x00\x66\x32\x03\x0cSKETCH_001\0\xe0\x12\x34\x56\x78\xca\xbc\xde\xf0\x01\x02\x90\x00\x00"
    );
}

#[test]
fn om_index_rejects_unframed_six_tagged_product_record() {
    let mut bytes = indexed_om_section();
    let product = b"\x04\x01\x0eNX 2027.3102\0";
    let start = find(&bytes, product).unwrap();
    bytes[start] = 6;

    assert!(indexed_sections(&bytes, &section_budget()).is_empty());
}

fn six_tagged_indexed_section() -> (Vec<u8>, usize, usize) {
    let mut bytes = vec![
        0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, b'O', b'M', 1, 1,
    ];
    let index = bytes.len();
    bytes.extend_from_slice(&[0; 16]);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    for id in [1_u32, 11, 22] {
        bytes.extend_from_slice(&id.to_le_bytes());
    }
    let product_start = bytes.len();
    bytes.extend_from_slice(b"\x06\x01\x05NX \0\x04\x03a\0");
    bytes.extend_from_slice(b"additional metadata");
    let first = bytes.len();
    bytes.extend_from_slice(b"first entity");
    let second = bytes.len();
    bytes.extend_from_slice(b"second entity");
    let end = bytes.len();
    for (ordinal, position) in [first, second, end].into_iter().enumerate() {
        let value = u32::try_from(position - 14).unwrap();
        let at = index + 4 * (ordinal + 1);
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let payload_len = u32::try_from(bytes.len() - 16).unwrap();
    bytes[8..12].copy_from_slice(&payload_len.to_be_bytes());
    (bytes, product_start, second)
}

#[test]
fn om_index_uses_section_origin_after_product_preamble() {
    let (bytes, product_start, second) = six_tagged_indexed_section();
    let sections = indexed_sections(&bytes, &section_budget());
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].base, 14);
    let records = sections[0].as_fixed().unwrap();
    assert_eq!(records[0].object_id.0, 11);
    assert_eq!(records[0].bytes, &bytes[product_start..second]);
    assert_eq!(records[1].object_id.0, 22);
    assert_eq!(records[1].offset, second);
    assert_eq!(records[1].bytes, b"second entity");
}

#[test]
fn om_index_rejects_six_tagged_compact_storage() {
    let (mut bytes, _, _) = six_tagged_indexed_section();
    let payload_len = u32::try_from(bytes.len() - 12).unwrap();
    bytes[8..12].copy_from_slice(&payload_len.to_be_bytes());
    assert!(indexed_sections(&bytes, &section_budget()).is_empty());
}

#[test]
fn om_size_frame_bounds_its_type_declarations() {
    let bytes = size_framed_om_section();
    let sections = sections(&bytes).unwrap();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].offset, 0);
    assert_eq!(sections[0].byte_len, bytes.len());
    assert_eq!(sections[0].types.len(), 2);
    assert_eq!(sections[0].types[0].name, "UGS::FEATURE_RECORD");
    assert_eq!(
        &sections[0].types[0].registry_tail[1..],
        &[0x81, 0x21, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x06]
    );
    assert_eq!(sections[0].types[1].registry_tail[0], 0x65);
    assert_eq!(sections[0].fields.len(), 2);
    assert_eq!(sections[0].fields[0].name, "m_target");
    assert_eq!(sections[0].fields[1].registry_tail[0], 0x81);
    assert_eq!(sections[0].record_area, None);

    let mut truncated = bytes;
    truncated.pop();
    assert!(crate::om::sections(&truncated).unwrap().is_empty());
}

#[test]
fn om_size_frame_accepts_exact_terminal_twelve_byte_envelope() {
    let mut bytes = size_framed_om_section();
    let payload_len = u32::try_from(bytes.len() - 12).expect("short OM fixture");
    bytes[8..12].copy_from_slice(&payload_len.to_be_bytes());
    let sections = sections(&bytes).unwrap();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].byte_len, bytes.len());
    assert_eq!(sections[0].types[0].name, "UGS::FEATURE_RECORD");

    bytes.push(0);
    assert!(crate::om::sections(&bytes).unwrap().is_empty());
}

#[test]
fn om_size_frame_uses_validated_internal_record_area_pointer() {
    let bytes = size_framed_om_section_with_record_area();
    let section = sections(&bytes).unwrap().remove(0);
    let offset = section.record_area.expect("record area").offset;
    assert_eq!(offset, size_framed_om_section().len() + 20);
    assert_eq!(
        section.record_area.expect("record area").bytes,
        &bytes[offset..]
    );
    assert_eq!(&bytes[offset + 12..offset + 15], &[0x05, 0x01, 0x0e]);

    let mut invalid = bytes;
    invalid[offset + 12] = 1;
    assert_eq!(sections(&invalid).unwrap()[0].record_area, None);
}

mod record_area_and_operation_frames;
