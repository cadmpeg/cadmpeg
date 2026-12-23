// SPDX-License-Identifier: Apache-2.0
//! V5 hatch compatibility-userdata admission and retention contracts.

use cadmpeg_test_support::EditableDecodeResult;

use super::fixtures::{assert_hatch_basepoint, retained_hatch};
use super::{assert_retained_object, assert_valid, decode_object};
use crate::chunks::ArchiveVersion;
use crate::test_support::{integer_option, native_option};
use crate::wire::Uuid;

const HATCH_OBJECT_TYPE: i64 = 0x0001_0000;
const OPENNURBS5_APPLICATION: Uuid = Uuid::from_canonical([
    0xc8, 0xcd, 0xa5, 0x97, 0xd9, 0x57, 0x46, 0x25, 0xa4, 0xb3, 0xa0, 0xb5, 0x10, 0xfc, 0x30, 0xd4,
]);

fn legacy_v5_hatch_payload() -> Vec<u8> {
    let mut payload = crate::hatch::tests::version_two_hatch_payload();
    payload[0] = 0x11;
    payload.truncate(payload.len() - 16);
    payload
}

fn anonymous_major(archive: ArchiveVersion, major: i32, body: &[u8]) -> Vec<u8> {
    let payload = [
        major.to_le_bytes().as_slice(),
        0_i32.to_le_bytes().as_slice(),
        body,
    ]
    .concat();
    crate::test_support::test_dump::crc_chunk(archive, 0x4000_8000, &payload)
}

fn hatch_extra_payload(archive: ArchiveVersion, major: i32, malformed: bool) -> Vec<u8> {
    let mut body = vec![0; 16];
    body.extend(2.5_f64.to_le_bytes());
    if !malformed {
        body.extend(3.5_f64.to_le_bytes());
    }
    let mut payload = anonymous_major(archive, major, &body);
    payload.extend([0xde, 0xad]);
    payload
}

fn userdata(archive: ArchiveVersion, major: i32, malformed: bool) -> Vec<u8> {
    crate::test_support::test_dump::class_userdata_v2_with_class_and_item_direct_payload(
        archive,
        crate::hatch::V5_HATCH_EXTRA.to_wire(),
        crate::hatch::V5_HATCH_EXTRA.to_wire(),
        OPENNURBS5_APPLICATION.to_wire(),
        50,
        202_608_010,
        &hatch_extra_payload(archive, major, malformed),
    )
}

fn hatch_record(archive: ArchiveVersion, userdata: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::object_record_with_class_userdata(
        archive,
        HATCH_OBJECT_TYPE,
        crate::hatch::CLASS.to_wire(),
        &legacy_v5_hatch_payload(),
        userdata,
    )
}

fn assert_object_record(result: &EditableDecodeResult, record: &[u8]) {
    assert_retained_object(result, record, "hatch object record is retained");
}

#[test]
fn current_v5_hatch_extra_reaches_the_hatch_basepoint() {
    let archive = ArchiveVersion::V5;
    let record = hatch_record(archive, &userdata(archive, 1, false));
    let result = decode_object(202_608_010, &record);

    let hatch = retained_hatch(&result);
    assert_hatch_basepoint(hatch, Some([2.5, 3.5]));
    assert_eq!(
        native_option(hatch, "pattern_index"),
        Some(&integer_option(7))
    );
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_object_record(&result, &record);
    assert_valid(&result);
}

#[test]
fn future_v5_hatch_extra_retains_typed_hatch_and_complete_object_record() {
    let archive = ArchiveVersion::V5;
    let record = hatch_record(archive, &userdata(archive, 2, false));
    let result = decode_object(202_608_010, &record);

    assert_hatch_basepoint(retained_hatch(&result), None);
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("hatch userdata extension failed")
            && loss.message.contains("unsupported V5 hatch-extra version")
    }));
    assert_object_record(&result, &record);
    assert_valid(&result);
}

#[test]
fn malformed_v5_hatch_extra_retains_typed_hatch_and_complete_object_record() {
    let archive = ArchiveVersion::V5;
    let record = hatch_record(archive, &userdata(archive, 1, true));
    let result = decode_object(202_608_010, &record);

    assert_hatch_basepoint(retained_hatch(&result), None);
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("hatch userdata extension failed")
            && loss.message.contains("exceeds bound")
    }));
    assert_object_record(&result, &record);
    assert_valid(&result);
}
