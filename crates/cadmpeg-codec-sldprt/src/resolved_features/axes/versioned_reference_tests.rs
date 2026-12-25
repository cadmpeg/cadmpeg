// SPDX-License-Identifier: Apache-2.0

use super::line_reference_tail_axes;

/// A version-3400 record: a handle pair, a zero u32, a point on the z-axis
/// side and the unit direction `+z`, then zero bytes and a class marker. Its
/// bytes also form a line block after a 12-byte gap.
fn version_3400_record() -> Vec<u8> {
    let mut payload = Vec::new();
    for _ in 0..2 {
        payload.extend([0xc7, 0xcf, 0xff, 0xff]);
    }
    payload.extend(0_u32.to_le_bytes());
    for value in [0.0_f64, 0.02, 0.01, 0.0, 0.0, 1.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend([0; 17]);
    payload.extend([0xff, 0xff, 1, 0]);
    payload
}

#[test]
fn version_3400_record_is_a_line_block_only_at_a_later_or_unknown_version() {
    let payload = version_3400_record();
    assert!(line_reference_tail_axes(&payload, 0, payload.len(), Some(3400)).is_empty());
    for version in [Some(3800), None] {
        assert_eq!(
            line_reference_tail_axes(&payload, 0, payload.len(), version).len(),
            1,
            "{version:?}"
        );
    }
}
