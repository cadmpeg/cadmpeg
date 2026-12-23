// SPDX-License-Identifier: Apache-2.0
//! V5 angular-dimension extension admission and retention contracts.

use crate::test_support::test_dump::versioned_anonymous_chunk;
use cadmpeg_test_support::EditableDecodeResult;

use super::fixtures::{legacy_dimension_annotation, opennurbs5_userdata};
use super::{assert_retained_object, assert_valid, decode_object};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::pmi::{PmiDimensionKind, PmiQuantity, PmiValue};

use crate::chunks::ArchiveVersion;
use crate::test_support::length_option;

const EXPECTED_ANGLE: f64 = std::f64::consts::PI / 3.0;

fn legacy_angular_payload(archive: ArchiveVersion) -> Vec<u8> {
    let mut outer = legacy_dimension_annotation(
        archive,
        3,
        &[
            [0.0, 0.0],
            [2.5, 0.0],
            [2.0, 3.464_101_615_137_754_4],
            [5.196_152_422_706_632, 3.0],
        ],
    );
    outer.extend(EXPECTED_ANGLE.to_le_bytes());
    outer.extend(6.0_f64.to_le_bytes());
    crate::test_support::test_dump::anonymous_chunk(archive, 0, &outer)
}

fn dimension_extension_payload(archive: ArchiveVersion, major: i32, malformed: bool) -> Vec<u8> {
    let mut body = 2.5_f64.to_le_bytes().to_vec();
    if !malformed {
        body.extend(4.0_f64.to_le_bytes());
    }
    let child = versioned_anonymous_chunk(archive, major, 0, &body);
    let mut payload = child;
    payload.extend([0xde, 0xad]);
    payload
}

fn userdata(archive: ArchiveVersion, major: i32, malformed: bool) -> Vec<u8> {
    opennurbs5_userdata(
        archive,
        crate::dimensions::V5_ANGULAR_EXTRA,
        &dimension_extension_payload(archive, major, malformed),
    )
}

fn dimension_record(archive: ArchiveVersion, userdata: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::object_record_with_class_userdata(
        archive,
        0x200,
        crate::dimensions::V5_ANGULAR.to_wire(),
        &legacy_angular_payload(archive),
        userdata,
    )
}

fn assert_object_record(result: &EditableDecodeResult, record: &[u8]) {
    assert_retained_object(
        result,
        record,
        "angular dimension object record is retained",
    );
}

#[test]
fn current_v5_angular_dimension_extension_reaches_dimension_semantics() {
    let archive = ArchiveVersion::V5;
    let userdata = userdata(archive, 1, false);
    let record = dimension_record(archive, &userdata);
    let result = decode_object(202_608_010, &record);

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
    let result = decode_object(202_608_010, &record);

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
    let result = decode_object(202_608_010, &record);

    assert!(result.ir().model.pmi.is_empty());
    assert_object_record(&result, &record);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("dimension extension retained")
            && loss.message.contains("exceeds bound")
    }));
    assert_valid(&result);
}
