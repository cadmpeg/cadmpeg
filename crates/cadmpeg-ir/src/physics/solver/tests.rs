// SPDX-License-Identifier: Apache-2.0

use crate::design::units::Quantity;

#[test]
fn a_quantity_converts_by_the_powers_of_its_units() {
    let torque_per_degree = Quantity::of(2, 1, -1, -2);
    let factor = torque_per_degree.factor(1000.0, 2.0, std::f64::consts::PI / 180.0, 60.0);
    let expected = 1000.0 * 1000.0 * 2.0 * 180.0 / std::f64::consts::PI / 3600.0;
    assert!((factor - expected).abs() <= expected * f64::EPSILON * 4.0);
    assert_eq!(Quantity::REAL.factor(1000.0, 2.0, 3.0, 4.0), 1.0);
}
