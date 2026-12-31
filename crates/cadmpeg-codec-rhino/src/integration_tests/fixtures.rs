// SPDX-License-Identifier: Apache-2.0
//! Byte and projection fixtures shared by the userdata integration suites.

use cadmpeg_test_support::EditableDecodeResult;

use crate::chunks::ArchiveVersion;
use crate::test_support::{length_option, native_feature, native_option};

pub(super) fn plane() -> Vec<u8> {
    [
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0,
    ]
    .into_iter()
    .flat_map(f64::to_le_bytes)
    .collect()
}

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

pub(super) fn legacy_dimension_annotation(
    archive: ArchiveVersion,
    kind: i32,
    points: &[[f64; 2]],
) -> Vec<u8> {
    crate::test_support::test_dump::LegacyAnnotation {
        kind,
        plane: plane(),
        points,
        text: "<>",
        user_positioned: 1,
        style_index: 4,
    }
    .chunk(archive, 0, true, "formula", [-1, 17])
}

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
