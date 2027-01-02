// SPDX-License-Identifier: Apache-2.0

use crate::test_support::lp_utf16;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;

fn indexed_header(bytes: &mut Vec<u8>, class_tag: [u8; 3], record_index: u32) -> usize {
    let start = bytes.len();
    crate::test_support::indexed_header(bytes, class_tag, record_index);
    start
}

fn compact_reference_fixture() -> (Vec<u8>, DesignRecordHeader, usize, u32) {
    let record_index = 40;
    let reference = 17_u32;
    let mut bytes = Vec::new();
    let start = indexed_header(&mut bytes, *b"320", record_index);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&(record_index + 3).to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    lp_utf16(&mut bytes, "dfa12ed5-41e3-47c2-947d-286843e235df");
    lp_utf16(&mut bytes, "15afb570-2968-417f-8485-96c81b2d332f");
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    indexed_header(&mut bytes, *b"259", record_index);
    indexed_header(&mut bytes, *b"306", record_index + 1);
    indexed_header(&mut bytes, *b"291", record_index + 2);
    let identity = indexed_header(&mut bytes, *b"428", record_index + 3);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&reference.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    indexed_header(&mut bytes, *b"457", record_index + 4);
    let header = DesignRecordHeader {
        id: String::new(),
        record_index,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "320".to_owned(),
        )
        .unwrap(),
        byte_offset: u64_from_index(start),
    };

    (bytes, header, identity, reference)
}

fn marked(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&record.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
}

/// A plane selection whose identity record holds no identity, and the frame
/// record that its reference names.
fn selection_with_frame(marker: u8, second_axis: [f64; 3]) -> (Vec<u8>, DesignRecordHeader, usize) {
    const FRAME: u32 = 90;
    let (mut bytes, header, ..) = compact_reference_fixture();
    let paired = bytes.windows(7).position(|at| at == b"\x03\0\0\x00259");
    bytes.truncate(paired.unwrap());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    marked(&mut bytes, FRAME);
    bytes.extend_from_slice(&[0; 8]);
    indexed_header(&mut bytes, *b"259", header.record_index);
    let frame = indexed_header(&mut bytes, *b"260", FRAME);
    bytes.extend_from_slice(&[0; 11]);
    for vector in [[1.5, -2.0, 0.25], [0.0, 1.0, 0.0], second_axis] {
        for value in vector {
            bytes.extend_from_slice(&f64::to_le_bytes(value));
        }
    }
    bytes.push(marker);
    marked(&mut bytes, FRAME + 1);
    indexed_header(&mut bytes, *b"261", FRAME + 1);
    (bytes, header, frame)
}

#[test]
fn a_plane_selection_names_the_record_of_its_frame() {
    use crate::design::decode::operands::entity_selections::selection_plane_frame;
    use cadmpeg_f3d_native::records::feature::mirror::PLANE_FRAME_TYPE;
    use cadmpeg_ir::math::{Point3, Vector3};
    let read = |(bytes, header, _): &(Vec<u8>, DesignRecordHeader, usize), version: u32| {
        let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
        let types = crate::design::decode::meta::StreamTypes::from_iter([(
            90,
            (PLANE_FRAME_TYPE.0, version),
        )]);
        selection_plane_frame(bytes, &records, header, &types)
    };
    let stored = selection_with_frame(1, [0.0, 0.0, 1.0]);
    let frame = read(&stored, PLANE_FRAME_TYPE.1).expect("plane frame");
    assert_eq!(frame.record_index, 90);
    assert_eq!(frame.origin_offset, u64_from_index(stored.2 + 22));
    assert_eq!(frame.origin.get(), Point3::new(1.5, -2.0, 0.25));
    assert_eq!(
        frame.normal().map(Vector3::from),
        Some(Vector3::new(1.0, 0.0, 0.0))
    );
    assert_eq!(read(&stored, PLANE_FRAME_TYPE.1 + 1), None);
    let axes = selection_with_frame(1, [0.0, 0.6, 0.8]);
    assert_eq!(read(&axes, PLANE_FRAME_TYPE.1), None);
    let marker = selection_with_frame(0, [0.0, 0.0, 1.0]);
    assert_eq!(read(&marker, PLANE_FRAME_TYPE.1), None);
}

#[test]
fn a_plane_selection_reads_its_type_in_either_letter_case() {
    use crate::design::decode::operands::entity_selections::selection_plane_frame;
    use cadmpeg_f3d_native::records::feature::mirror::PLANE_FRAME_TYPE;
    let (bytes, header, _) = selection_with_frame(1, [0.0, 0.0, 1.0]);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let lower = PLANE_FRAME_TYPE.0.to_ascii_lowercase();
    let types = crate::design::decode::meta::StreamTypes::from_iter([(
        90,
        (lower.as_str(), PLANE_FRAME_TYPE.1),
    )]);

    let frame = selection_plane_frame(&bytes, &records, &header, &types).expect("plane frame");

    assert_eq!(frame.record_index, 90);
}
