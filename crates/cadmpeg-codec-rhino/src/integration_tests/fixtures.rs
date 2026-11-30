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
    assert!(result.ir().model.features.is_empty());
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
