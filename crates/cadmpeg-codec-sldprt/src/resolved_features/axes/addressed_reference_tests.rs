// SPDX-License-Identifier: Apache-2.0

use super::line_reference_tail_axes;

fn addressed_axis() -> Vec<u8> {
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
fn addressed_axis_tail_preserves_point_and_direction() {
    let payload = addressed_axis();
    let axes = line_reference_tail_axes(&payload, 0, payload.len(), false);
    assert_eq!(axes.len(), 1);
    assert_eq!(axes[0].0.get().z, 30.0);
    assert_eq!(axes[0].1.as_raw().z, -1.0);
}

#[test]
fn addressed_axis_tail_requires_sentinel_and_zero_padding() {
    for offset in [20, 32, 36] {
        let mut payload = addressed_axis();
        payload[offset] ^= 1;
        assert!(line_reference_tail_axes(&payload, 0, payload.len(), false).is_empty());
    }
}

#[test]
fn addressed_axis_tail_requires_complete_boundary() {
    let payload = addressed_axis();
    for end in 0..payload.len() {
        assert!(line_reference_tail_axes(&payload[..end], 0, end, false).is_empty());
    }
}
