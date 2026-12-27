// SPDX-License-Identifier: Apache-2.0
//! The rounding between a formula and the value stored beside it.

use super::{real, value_of};
use crate::design::expr_eval::Value;
use crate::design::units::Quantity;
use crate::units::Tolerances;

/// `0.1 + 0.2 - 0.3` leaves a rounding error of 5.6e-17 where the source stores
/// zero.
#[test]
fn a_number_that_cancels_agrees_with_a_stored_zero() {
    let stored = |value: f64| Value::Number {
        value: real(value),
        quantity: Quantity::REAL,
    };
    let agrees = |text: &str, value: f64| {
        let evaluated = value_of(text).unwrap();
        evaluated.agrees(&stored(value), &Tolerances::default(), false)
    };
    assert!(agrees("0.1 + 0.2 - 0.3", 0.0));
    assert!(!agrees("1e-8", 0.0));
    assert!(agrees("1e6 + 1e-4", 1e6));
    assert!(!agrees("1e6 + 1e-2", 1e6));
}
