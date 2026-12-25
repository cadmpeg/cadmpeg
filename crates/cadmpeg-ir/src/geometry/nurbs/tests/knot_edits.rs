// SPDX-License-Identifier: Apache-2.0
use crate::geometry::nurbs::NurbsError;

#[test]
fn knot_edit_refuses_non_finite_before_order_and_keeps_the_curve() {
    let mut curve = super::curve();
    let before = curve.clone();
    assert_eq!(
        curve.edit_knots(|knots| {
            knots.reverse();
            knots[0] = f64::INFINITY;
        },),
        Err(NurbsError::Structure(
            "knots contains a non-finite value".into()
        ))
    );
    assert_eq!(curve, before);
}
