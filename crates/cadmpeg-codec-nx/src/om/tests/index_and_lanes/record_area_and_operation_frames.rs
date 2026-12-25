// SPDX-License-Identifier: Apache-2.0
//! Record-area and operation-frame fixtures.

use super::{sections, size_framed_om_section};

fn legacy_feature_om_section_with_record_area() -> Vec<u8> {
    let mut bytes = vec![0xff; 16];
    bytes[12..14].copy_from_slice(b"OM");
    bytes.extend_from_slice(&[0, 1, 2]);
    let class_name = b"UGS::FEATURE_RECORD";
    bytes.push(u8::try_from(class_name.len() + 1).expect("fixture value fits u8"));
    bytes.extend_from_slice(class_name);
    bytes.push(0xa0);
    bytes.extend_from_slice(&[0x81, 0x21, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0x06]);
    let pointer_offset = bytes.len();
    let record_area_offset = pointer_offset + 20;
    bytes.push(0x01);
    bytes.extend_from_slice(
        &(u32::try_from(record_area_offset - 1).expect("fixture value fits u32")).to_le_bytes(),
    );
    bytes.resize(record_area_offset, 0);
    bytes.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    bytes.extend_from_slice(b"\x01\x0eNX 1980.1700\0");
    bytes.extend_from_slice(
        b"\x80\xcd\x01\x04\x01\x2f\xa4\x7a\xe1\x47\xae\x14\x7b\xff\xff\xff\xff\xff\xff\x03\x07UNITE\0",
    );
    let payload_len = u32::try_from(bytes.len() - 16).expect("fixture value fits u32");
    bytes[8..12].copy_from_slice(&payload_len.to_be_bytes());
    bytes
}

#[test]
fn om_feature_section_accepts_the_legacy_record_area_pointer_and_product_frame() {
    let bytes = legacy_feature_om_section_with_record_area();
    let section = sections(&bytes).unwrap().remove(0);
    let record_area_offset = section.record_area.expect("record area").offset;
    assert_eq!(
        record_area_offset,
        16 + 3 + 1 + b"UGS::FEATURE_RECORD".len() + 1 + 12 + 20
    );
    assert_eq!(
        section
            .record_area_header()
            .expect("record header")
            .product
            .value
            .as_str(),
        "NX 1980.1700"
    );
    assert_eq!(section.operation_labels().len(), 1);
    assert_eq!(section.operation_labels()[0].value, "UNITE");

    let mut invalid = bytes;
    invalid[record_area_offset + 13] = 0x02;
    assert!(sections(&invalid).unwrap()[0].record_area.is_none());
}

#[test]
fn om_registry_uses_the_bounded_record_area_as_its_registry_end() {
    let mut bytes = size_framed_om_section();
    bytes.extend(std::iter::repeat_n(0xa5, 4097));
    bytes.extend_from_slice(&[
        u8::try_from(b"m_lateField".len() + 1).expect("fixture value fits u8"),
        b'm',
        b'_',
        b'l',
        b'a',
        b't',
        b'e',
        b'F',
        b'i',
        b'e',
        b'l',
        b'd',
        0x82,
    ]);
    let pointer_offset = bytes.len();
    let record_area_offset = pointer_offset + 20;
    bytes.extend_from_slice(
        &(u32::try_from(record_area_offset).expect("fixture value fits u32")).to_le_bytes(),
    );
    bytes.resize(record_area_offset, 0);
    bytes.extend_from_slice(&[13, 0, 0, 0, 14, 0, 0, 0, 44, 0, 0, 0]);
    bytes.extend_from_slice(b"\x05\x01\x0eNX 2027.3102\0");
    let payload_len = u32::try_from(bytes.len() - 16).expect("synthetic section fits");
    bytes[8..12].copy_from_slice(&payload_len.to_be_bytes());

    let section = sections(&bytes).unwrap().remove(0);
    assert_eq!(
        section.fields.last().expect("late field").name,
        "m_lateField"
    );
    assert_eq!(
        section.record_area.map(|area| area.offset),
        Some(record_area_offset)
    );
}
