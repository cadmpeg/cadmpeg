// SPDX-License-Identifier: Apache-2.0
//! Byte and projection fixtures shared by the userdata integration suites.

use cadmpeg_test_support::EditableDecodeResult;

use crate::chunks::ArchiveVersion;
use crate::test_support::{length_option, native_feature, native_option};

/// The world plane an annotation userdata payload carries.
pub(super) fn plane() -> Vec<u8> {
    [
        0.0, 0.0, 0.0, // origin
        1.0, 0.0, 0.0, // x axis
        0.0, 1.0, 0.0, // y axis
        0.0, 0.0, 1.0, // z axis
        0.0, 0.0, 1.0, 0.0, // equation
    ]
    .into_iter()
    .flat_map(f64::to_le_bytes)
    .collect()
}

/// Wrap `body` in an anonymous chunk carrying a major and a minor version.
pub(super) fn anonymous_major(
    archive: ArchiveVersion,
    major: i32,
    minor: i32,
    body: &[u8],
) -> Vec<u8> {
    let mut payload = major.to_le_bytes().to_vec();
    payload.extend(minor.to_le_bytes());
    payload.extend(body);
    crate::test_support::test_dump::crc_chunk(archive, 0x4000_8000, &payload)
}

/// The feature of the one hatch object in `result`, with its loop curves and
/// its fill loss.
pub(super) fn retained_hatch(
    result: &EditableDecodeResult,
) -> &cadmpeg_ir::design::feature::Feature {
    let feature = native_feature(result.ir(), "hatch");
    assert!(!result.ir().geometry.curves.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == crate::loss::RhinoLossCode::HatchFillNotTransferred.kind() }));
    feature
}

/// Asserts that `hatch` states the base point `expected`, in millimetres.
pub(super) fn assert_hatch_basepoint(
    hatch: &cadmpeg_ir::design::feature::Feature,
    expected: Option<[f64; 2]>,
) {
    for (key, index) in [("basepoint.x", 0), ("basepoint.y", 1)] {
        assert_eq!(
            native_option(hatch, key).cloned(),
            expected.map(|point| length_option(point[index])),
            "{key}"
        );
    }
}

/// The anonymous 1.3 dimension record of a legacy dimension of type `kind`.
pub(super) fn legacy_dimension_annotation(
    archive: ArchiveVersion,
    kind: i32,
    points: &[[f64; 2]],
) -> Vec<u8> {
    let mut annotation = kind.to_le_bytes().to_vec();
    annotation.extend(0_i32.to_le_bytes());
    annotation.extend(plane());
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
    crate::test_support::test_dump::anonymous_chunk(archive, 3, &annotation)
}

/// A version 5 userdata of the openNURBS 5 application with the extension class
/// `class`.
pub(super) fn opennurbs5_userdata(
    archive: ArchiveVersion,
    class: crate::wire::Uuid,
    payload: &[u8],
) -> Vec<u8> {
    let application = crate::wire::Uuid::from_canonical([
        0xc8, 0xcd, 0xa5, 0x97, 0xd9, 0x57, 0x46, 0x25, 0xa4, 0xb3, 0xa0, 0xb5, 0x10, 0xfc, 0x30,
        0xd4,
    ]);
    crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
        archive,
        class.to_wire(),
        application.to_wire(),
        50,
        202_608_010,
        payload,
    )
}
