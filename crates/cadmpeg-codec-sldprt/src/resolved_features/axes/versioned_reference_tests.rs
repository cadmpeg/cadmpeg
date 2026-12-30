// SPDX-License-Identifier: Apache-2.0

use super::line_block_axes;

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
    assert!(line_block_axes(&payload, 0, payload.len(), Some(3400), |_| true).is_empty());
    for version in [Some(3800), None] {
        assert_eq!(
            line_block_axes(&payload, 0, payload.len(), version, |block| block
                .terminated)
            .len(),
            1,
            "{version:?}"
        );
    }
}
