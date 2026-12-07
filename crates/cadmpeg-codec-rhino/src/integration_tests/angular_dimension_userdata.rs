// SPDX-License-Identifier: Apache-2.0
//! V5 angular-dimension extension admission and retention contracts.

use cadmpeg_test_support::EditableDecodeResult;

use super::fixtures::{anonymous_major, plane};
use super::{assert_valid, decode};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::pmi::{PmiDimensionKind, PmiQuantity, PmiValue};

use crate::chunks::{ArchiveVersion, TCODE_CRC};
use crate::test_support::length_option;
use crate::test_support::test_archive as support;
use crate::wire::Uuid;

const OPENNURBS5_APPLICATION: Uuid = Uuid::from_canonical([
    0xc8, 0xcd, 0xa5, 0x97, 0xd9, 0x57, 0x46, 0x25, 0xa4, 0xb3, 0xa0, 0xb5, 0x10, 0xfc, 0x30, 0xd4,
]);
const EXPECTED_ANGLE: f64 = std::f64::consts::PI / 3.0;

fn legacy_angular_payload(archive: ArchiveVersion) -> Vec<u8> {
    let mut annotation = 3_i32.to_le_bytes().to_vec();
    annotation.extend(0_i32.to_le_bytes());
    annotation.extend(plane());
    let points: [[f64; 2]; 4] = [
        [0.0, 0.0],
        [2.5, 0.0],
        [2.0, 3.464_101_615_137_754_4],
        [5.196_152_422_706_632, 3.0],
    ];
    annotation.extend((i32::try_from(points.len()).expect("fixture value fits i32")).to_le_bytes());
    for point in points {
        annotation.extend(point[0].to_le_bytes());
        annotation.extend(point[1].to_le_bytes());
    }
    annotation.extend(crate::test_support::test_dump::utf16_bytes("<>"));
    annotation.extend(1_i32.to_le_bytes());
    annotation.extend(4_i32.to_le_bytes());
    annotation.extend(1.5_f64.to_le_bytes());
    annotation.extend(0_i32.to_le_bytes());
    annotation.push(1);
    annotation.extend(crate::test_support::test_dump::utf16_bytes("formula"));
    annotation.extend((-1_i32).to_le_bytes());
    annotation.extend(17_i32.to_le_bytes());
    let annotation = crate::test_support::test_dump::anonymous_chunk(archive, 3, &annotation);
    let mut outer = annotation;
    outer.extend(EXPECTED_ANGLE.to_le_bytes());
    outer.extend(6.0_f64.to_le_bytes());
    crate::test_support::test_dump::anonymous_chunk(archive, 0, &outer)
}

fn dimension_extension_payload(archive: ArchiveVersion, major: i32, malformed: bool) -> Vec<u8> {
    let mut body = 2.5_f64.to_le_bytes().to_vec();
    if !malformed {
        body.extend(4.0_f64.to_le_bytes());
    }
    let child = anonymous_major(archive, major, 0, &body);
    let mut payload = child;
    payload.extend([0xde, 0xad]);
    payload
}

fn userdata(archive: ArchiveVersion, major: i32, malformed: bool) -> Vec<u8> {
    crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
        archive,
        crate::dimensions::V5_ANGULAR_EXTRA.to_wire(),
        OPENNURBS5_APPLICATION.to_wire(),
        50,
        202_608_010,
        &dimension_extension_payload(archive, major, malformed),
    )
}

fn dimension_record(archive: ArchiveVersion, userdata: &[u8]) -> Vec<u8> {
    let object_type = crate::test_support::test_dump::short_chunk(archive, 0x8200_0071, 0x200);
    let class_uuid_wire = crate::dimensions::V5_ANGULAR.to_wire();
    let mut uuid_body = class_uuid_wire.to_vec();
    uuid_body.extend(crc32fast::hash(&class_uuid_wire).to_le_bytes());
    let class_uuid = crate::test_support::test_dump::long_chunk(archive, 0x0002_fffb, &uuid_body);
    let class_data = crate::test_support::test_dump::crc_chunk(
        archive,
        0x0002_fffc,
        &legacy_angular_payload(archive),
    );
    let class_end = crate::test_support::test_dump::short_chunk(archive, 0x8002_7fff, 0);
    let class = crate::test_support::test_dump::long_chunk(
        archive,
        0x0002_7ffa,
        &[class_uuid, class_data, userdata.to_vec(), class_end].concat(),
    );
    let object_end = crate::test_support::test_dump::short_chunk(archive, 0x8200_007f, 0);
    crate::test_support::test_dump::nested_crc_chunk(
        archive,
        0x2000_8070 | TCODE_CRC,
        &[object_type, class, object_end].concat(),
    )
}

fn assert_object_record(result: &EditableDecodeResult, record: &[u8]) {
    let retained = result
        .source_fidelity()
        .retained_record("rhino:object:record#000000")
        .expect("angular dimension object record is retained");
    assert_eq!(retained.data(), Some(record));
}

#[test]
fn current_v5_angular_dimension_extension_reaches_dimension_semantics() {
    let archive = ArchiveVersion::V5;
    let userdata = userdata(archive, 1, false);
    let record = dimension_record(archive, &userdata);
    let result = decode(support::archive_writer(
        "50",
        202_608_010,
        std::slice::from_ref(&record),
    ));

    let (_, dimension) = crate::test_support::dimension(result.ir());
    assert_eq!(dimension.dimension, PmiDimensionKind::Angular);
    assert_eq!(
        dimension.literal_nominal(),
        PmiValue::new(EXPECTED_ANGLE, PmiQuantity::Angle)
    );
    let (shown, _) = crate::test_support::presentation(result.ir());
    assert_eq!(
        shown.native_options.get("rhino:extension_offsets"),
        Some(&NativeOption::List(vec![
            length_option(2.5),
            length_option(4.0)
        ]))
    );
    assert_object_record(&result, &record);
    assert_valid(&result);
}

#[test]
fn future_v5_angular_dimension_extension_keeps_record_and_drops_dimension() {
    let archive = ArchiveVersion::V5;
    let userdata = userdata(archive, 2, false);
    let record = dimension_record(archive, &userdata);
    let result = decode(support::archive_writer(
        "50",
        202_608_010,
        std::slice::from_ref(&record),
    ));

    assert!(result.ir().model.pmi.is_empty());
    assert_object_record(&result, &record);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("dimension extension retained")
            && loss.message.contains("unsupported dimension chunk major")
    }));
    assert_valid(&result);
}

#[test]
fn malformed_v5_angular_dimension_extension_keeps_record_and_drops_dimension() {
    let archive = ArchiveVersion::V5;
    let userdata = userdata(archive, 1, true);
    let record = dimension_record(archive, &userdata);
    let result = decode(support::archive_writer(
        "50",
        202_608_010,
        std::slice::from_ref(&record),
    ));

    assert!(result.ir().model.pmi.is_empty());
    assert_object_record(&result, &record);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("dimension extension retained")
            && loss.message.contains("exceeds bound")
    }));
    assert_valid(&result);
}
