// SPDX-License-Identifier: Apache-2.0
//! V5 dimension-extension class-userdata admission and retention contracts.

use crate::test_support::test_dump::versioned_anonymous_chunk;
use cadmpeg_test_support::EditableDecodeResult;

use super::fixtures::{legacy_dimension_annotation, opennurbs5_userdata};
use super::{assert_retained_object, assert_valid, decode_object};
use cadmpeg_ir::pmi::{PmiDimensionKind, PmiQuantity, PmiValue};

use crate::chunks::ArchiveVersion;
use crate::loss::RhinoLossCode;
use crate::test_support::{integer_option, real_option, text_option};
use crate::wire::Uuid;

const DIMENSION_PARENT: Uuid = Uuid::from_canonical([
    0x11, 0x11, 0x11, 0x11, 0x22, 0x22, 0x33, 0x33, 0x44, 0x44, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55,
]);
const DETAIL_MEASURED: Uuid = Uuid::from_canonical([
    0xaa, 0xaa, 0xaa, 0xaa, 0xbb, 0xbb, 0xcc, 0xcc, 0xdd, 0xdd, 0xee, 0xee, 0xee, 0xee, 0xee, 0xee,
]);

fn legacy_linear_payload(archive: ArchiveVersion) -> Vec<u8> {
    let annotation = legacy_dimension_annotation(
        archive,
        1,
        &[[0.0, 0.0], [0.0, 5.0], [3.0, 0.0], [3.0, 5.0], [1.0, 5.0]],
    );
    crate::test_support::test_dump::anonymous_chunk(archive, 0, &annotation)
}

fn dimension_extension_payload(archive: ArchiveVersion, major: i32, malformed: bool) -> Vec<u8> {
    let mut body = DIMENSION_PARENT.to_wire().to_vec();
    body.extend((-1_i32).to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    if !malformed {
        body.extend(2.5_f64.to_le_bytes());
        body.extend(DETAIL_MEASURED.to_wire());
    }
    let child = versioned_anonymous_chunk(archive, major, 2, &body);
    let mut payload = child;
    payload.extend([0xde, 0xad]);
    payload
}

fn userdata(archive: ArchiveVersion, major: i32, malformed: bool) -> Vec<u8> {
    opennurbs5_userdata(
        archive,
        crate::dimensions::V5_DIM_EXTRA,
        &dimension_extension_payload(archive, major, malformed),
    )
}

fn dimension_record(archive: ArchiveVersion, userdata: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::object_record_with_class_userdata(
        archive,
        0x200,
        crate::dimensions::V5_LINEAR.to_wire(),
        &legacy_linear_payload(archive),
        userdata,
    )
}

fn assert_object_record(result: &EditableDecodeResult, record: &[u8]) {
    assert_retained_object(result, record, "dimension object record is retained");
}

#[test]
fn current_v5_dimension_extension_reaches_dimension_semantics() {
    let archive = ArchiveVersion::V5;
    let userdata = userdata(archive, 1, false);
    let record = dimension_record(archive, &userdata);
    let result = decode_object(202_608_010, &record);

    let (annotation, dimension) = crate::test_support::dimension(result.ir());
    assert_eq!(dimension.dimension, PmiDimensionKind::Linear);
    assert_eq!(
        dimension.literal_nominal(),
        PmiValue::new(7.5, PmiQuantity::Length)
    );
    assert_eq!(
        annotation.native_options.get("rhino:distance_scale"),
        Some(&real_option(2.5))
    );
    assert_eq!(
        annotation.native_options.get("rhino:detail_measured"),
        Some(&text_option(&DETAIL_MEASURED.to_string()))
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == RhinoLossCode::DimensionDetailReferenceUnresolved.kind() }));
    let (shown, _) = crate::test_support::presentation(result.ir());
    assert_eq!(
        shown.native_options.get("rhino:arrow_position"),
        Some(&integer_option(-1))
    );
    assert_object_record(&result, &record);
    assert_valid(&result);
}

#[test]
fn future_v5_dimension_extension_keeps_record_and_drops_dimension() {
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
fn malformed_v5_dimension_extension_keeps_record_and_drops_dimension() {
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
