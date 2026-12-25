// SPDX-License-Identifier: Apache-2.0

use super::half;

#[test]
fn half_values() {
    assert_eq!(half(0x3C00), 1.0);
    assert_eq!(half(0xC000), -2.0);
    assert_eq!(half(0x3555), 0.333_251_953_125);
    assert_eq!(half(0x0001), 2.0_f64.powi(-24));
    assert_eq!(half(0x7BFF), 65_504.0);
    assert_eq!(half(0x7C00), f64::INFINITY);
    assert!(half(0x7E00).is_nan());
}
