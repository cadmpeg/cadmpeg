// SPDX-License-Identifier: Apache-2.0
use super::{angularly_equal, ANGULAR_TOLERANCE};

#[test]
fn angular_equality_has_one_inclusive_absolute_boundary() {
    assert!(angularly_equal(0.0, ANGULAR_TOLERANCE));
    assert!(angularly_equal(
        std::f64::consts::TAU,
        std::f64::consts::TAU - ANGULAR_TOLERANCE
    ));
    assert!(!angularly_equal(0.0, ANGULAR_TOLERANCE * 1.01));
}
