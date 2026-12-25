// SPDX-License-Identifier: Apache-2.0

use super::super::parse_circle_pcurve;
use crate::families::b5::graph::B5Record;

#[test]
fn circle_pcurve_rejects_unbounded_subdivision_counts() {
    let mut payload = vec![0x81, 0x81];
    payload.extend_from_slice(&[0; 16]);
    payload.extend_from_slice(&[0x05, 0x05]);
    for value in [1.0e-300, 0.0, 1.0, 1.0, 0.0] {
        payload.extend_from_slice(&f64::to_le_bytes(value));
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x19,
        object_id: 0,
        payload,
    };
    assert!(parse_circle_pcurve(&record, &[]).is_none());
}
