// SPDX-License-Identifier: Apache-2.0
//! V5 text-extra class-userdata admission and retention contracts.

use cadmpeg_test_support::EditableDecodeResult;

use super::fixtures::plane;
use super::{assert_valid, decode_object};
use crate::chunks::ArchiveVersion;
use crate::loss::RhinoLossCode;
use crate::test_support::test_dump::utf16_bytes;
use crate::wire::Uuid;

const LEGACY_TEXT: [u8; 16] = [
    0x46, 0xf7, 0x55, 0x41, 0xf4, 0x6b, 0x48, 0xbe, 0xaa, 0x7e, 0xb3, 0x53, 0xbb, 0xe0, 0x68, 0xa7,
];
const V5_TEXT_EXTRA: [u8; 16] = [
    0xd9, 0x04, 0x90, 0xa5, 0xdb, 0x86, 0x49, 0xf8, 0xbd, 0xa1, 0x90, 0x80, 0xb1, 0xf4, 0xe9, 0x76,
];
const OPENNURBS5_APPLICATION: [u8; 16] = [
    0xc8, 0xcd, 0xa5, 0x97, 0xd9, 0x57, 0x46, 0x25, 0xa4, 0xb3, 0xa0, 0xb5, 0x10, 0xfc, 0x30, 0xd4,
];

fn legacy_text_payload(archive: ArchiveVersion) -> Vec<u8> {
    let annotation = crate::test_support::test_dump::LegacyAnnotation {
        kind: 7,
        plane: plane(),
        points: &[],
        text: "legacy text",
        user_positioned: 0,
        style_index: 0,
    };
    let base = annotation.chunk(archive, 0, false, "", [0, -1]);
    crate::test_support::test_dump::anonymous_chunk(archive, 0, &base)
}

fn versioned_text_extra_payload(
    archive: ArchiveVersion,
    major: i32,
    include_fields: bool,
) -> Vec<u8> {
    let mut fields = Uuid::nil().to_wire().to_vec();
    fields.push(1);
    fields.extend(1_i32.to_le_bytes());
    fields.extend([0x11, 0x22, 0x33, 0x44]);
    if include_fields {
        fields.extend(0.375_f64.to_le_bytes());
    }
    fields.extend([0xaa, 0xbb]);

    let mut body = major.to_le_bytes().to_vec();
    body.extend(0_i32.to_le_bytes());
    body.extend(fields);
    crate::test_support::test_dump::crc_chunk(archive, 0x4000_8000, &body)
}

fn text_userdata(archive: ArchiveVersion, payload: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
        archive,
        Uuid::from_canonical(V5_TEXT_EXTRA).to_wire(),
        Uuid::from_canonical(OPENNURBS5_APPLICATION).to_wire(),
        50,
        202_608_010,
        payload,
    )
}

fn text_record(archive: ArchiveVersion, userdata: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::object_record_with_class_userdata(
        archive,
        0x20,
        Uuid::from_canonical(LEGACY_TEXT).to_wire(),
        &legacy_text_payload(archive),
        userdata,
    )
}

fn annotation(result: &EditableDecodeResult) -> &cadmpeg_ir::native::NativeRecord {
    let arena = &result.ir().native.namespace_any("rhino").unwrap().arenas()["annotations"];
    assert_eq!(arena.len(), 1);
    &arena[0]
}

fn assert_text_and_retention<'a>(
    result: &'a EditableDecodeResult,
    record: &[u8],
) -> &'a cadmpeg_ir::native::NativeRecord {
    let annotation = annotation(result);
    assert_eq!(annotation.field("kind"), Some(cadmpeg_core::json!("text")));
    let retained = result
        .source_fidelity()
        .retained_record("rhino:object:record#000000")
        .expect("text object record is retained");
    assert_eq!(retained.data(), Some(record));
    annotation
}

#[test]
fn current_v5_text_extra_reaches_annotation_native_fields() {
    let archive = ArchiveVersion::V5;
    let userdata = text_userdata(archive, &versioned_text_extra_payload(archive, 1, true));
    let record = text_record(archive, &userdata);
    let result = decode_object(202_608_010, &record);

    let annotation = assert_text_and_retention(&result, &record);
    let extra = annotation
        .field("v5_text_extra")
        .expect("current V5 text extra");
    assert_eq!(extra["parent_text_uuid"], serde_json::Value::Null);
    assert_eq!(extra["draw_mask"], cadmpeg_core::json!(true));
    assert_eq!(extra["mask_color_source"], cadmpeg_core::json!(1));
    assert_eq!(
        extra["mask_color"],
        cadmpeg_core::json!(cadmpeg_ir::native::bytes::NativeBytes::from([
            17, 34, 51, 68
        ]))
    );
    assert_eq!(extra["border_offset_factor"], cadmpeg_core::json!(0.375));
    assert_valid(&result);
}

#[test]
fn a_second_v5_text_extra_is_reported_and_the_first_is_used() {
    let archive = ArchiveVersion::V5;
    let first = versioned_text_extra_payload(archive, 1, true);
    let mut second = first.clone();
    let mask = second
        .windows(4)
        .position(|bytes| bytes == [0x11, 0x22, 0x33, 0x44])
        .expect("mask color");
    second[mask] = 0x55;
    let end = second.len() - 4;
    let checksum = crc32fast::hash(&second[12..end]);
    second[end..].copy_from_slice(&checksum.to_le_bytes());
    let userdata = [first, second]
        .map(|payload| text_userdata(archive, &payload))
        .concat();
    let record = text_record(archive, &userdata);
    let result = decode_object(202_608_010, &record);

    let extra = assert_text_and_retention(&result, &record)
        .field("v5_text_extra")
        .expect("first V5 text extra");
    assert_eq!(
        extra["mask_color"],
        cadmpeg_core::json!(cadmpeg_ir::native::bytes::NativeBytes::from([
            17, 34, 51, 68
        ]))
    );
    let duplicates = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == RhinoLossCode::DuplicateRecordResolved.kind())
        .count();
    assert_eq!(duplicates, 1);
}

#[test]
fn a_damaged_dimension_extension_leaves_the_dimension() {
    let archive = ArchiveVersion::V5;
    let points = [[0.0, 0.0], [0.0, 5.0], [3.0, 0.0], [3.0, 5.0], [1.0, 5.0]];
    let userdata = crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
        archive,
        crate::dimensions::V5_DIM_EXTRA.to_wire(),
        OPENNURBS5_APPLICATION,
        50,
        202_608_010,
        &[],
    );
    let record = crate::test_support::test_dump::object_record_with_class_userdata(
        archive,
        0x200,
        crate::dimensions::V5_LINEAR.to_wire(),
        &crate::dimensions::tests::legacy_payload(1, &points, &[]),
        &userdata,
    );
    let result = decode_object(202_608_010, &record);
    assert_eq!(result.ir().model.pmi.len(), 1);
    let dropped = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == RhinoLossCode::AnnotationUserdataDropped.kind())
        .count();
    assert_eq!(dropped, 1);
}
