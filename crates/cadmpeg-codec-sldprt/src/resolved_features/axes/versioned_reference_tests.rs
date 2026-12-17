// SPDX-License-Identifier: Apache-2.0

use super::line_reference_tail_axes;

fn versioned_axis() -> Vec<u8> {
    let mut payload = Vec::new();
    for _ in 0..3 {
        payload.extend([0xc7, 0xcf, 0xff, 0xff]);
    }
    payload.extend(0_u32.to_le_bytes());
    payload.extend(16000_u32.to_le_bytes());
    payload.extend([0; 12]);
    payload.extend([0xff; 4]);
    payload.extend(0_f64.to_le_bytes());
    for value in [0.05_f64, 0.0, 0.0, 0.03, 0.0, 0.0, -1.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.push(0);
    payload.extend([0xff, 0xff, 1, 0]);
    payload
}

#[test]
fn versioned_axis_tail_preserves_point_and_direction() {
    let payload = versioned_axis();
    let axes = line_reference_tail_axes(&payload, 0, payload.len(), Some(16_000));
    assert_eq!(axes.len(), 1);
    assert_eq!(axes[0].0.get().z, 30.0);
    assert_eq!(axes[0].1.as_raw().z, -1.0);
}

#[test]
fn versioned_axis_tail_requires_sentinel_and_zero_padding() {
    for offset in [20, 32, 36] {
        let mut payload = versioned_axis();
        payload[offset] ^= 1;
        assert!(line_reference_tail_axes(&payload, 0, payload.len(), Some(16_000)).is_empty());
    }
}

#[test]
fn versioned_axis_tail_requires_complete_boundary() {
    let payload = versioned_axis();
    for end in 0..payload.len() {
        assert!(line_reference_tail_axes(&payload[..end], 0, end, Some(16_000)).is_empty());
    }
}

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
