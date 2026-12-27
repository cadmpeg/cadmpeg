// SPDX-License-Identifier: Apache-2.0

use super::{decode, encode};

#[test]
fn a_value_rounds_to_the_nearest_even_binary16() {
    assert_eq!(encode(0.0), 0x0000);
    assert_eq!(encode(-0.0), 0x8000);
    assert_eq!(encode(1.0), 0x3C00);
    assert_eq!(encode(-2.0), 0xC000);
    assert_eq!(encode(65504.0), 0x7BFF);
    assert_eq!(encode(1e6), 0x7C00);
    assert_eq!(encode(2.0_f32.powi(-24)), 0x0001);
    assert_eq!(encode(1.0 + 2.0_f32.powi(-11)), 0x3C00);
    assert_eq!(encode(1.0 + 3.0 * 2.0_f32.powi(-11)), 0x3C02);
}

#[test]
fn binary16_values() {
    assert_eq!(decode(0x3C00), 1.0);
    assert_eq!(decode(0xC000), -2.0);
    assert_eq!(decode(0x3555), 0.333_251_953_125);
    assert_eq!(decode(0x0001), 2.0_f64.powi(-24));
    assert_eq!(decode(0x7BFF), 65_504.0);
    assert_eq!(decode(0x7C00), f64::INFINITY);
    assert!(decode(0x7E00).is_nan());
}
