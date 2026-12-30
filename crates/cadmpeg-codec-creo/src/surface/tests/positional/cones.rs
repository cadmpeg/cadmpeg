// SPDX-License-Identifier: Apache-2.0

use crate::surface::ApexConeHalfAngle;
use crate::surface::PositionalConeFrame;

#[test]
fn positional_cone_frame_rejects_nonfinite_or_invalid_components() {
    let valid = PositionalConeFrame::new(
        [0.0, 1.0, 2.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        ApexConeHalfAngle::new(std::f64::consts::FRAC_PI_4).expect("apex cone half angle"),
    )
    .expect("valid positional cone frame");

    assert!(PositionalConeFrame::new(
        {
            let mut value = valid.frame().origin();
            value[1] = f64::NAN;
            value
        },
        valid.frame().axis(),
        valid.frame().ref_direction(),
        valid.half_angle
    )
    .is_none());

    assert!(ApexConeHalfAngle::new(0.0).is_none());

    assert!(PositionalConeFrame::new(
        valid.frame().origin(),
        [0.0, 2.0, 0.0],
        valid.frame().ref_direction(),
        valid.half_angle
    )
    .is_none());

    assert!(PositionalConeFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        [0.0, 1.0, 0.0],
        valid.half_angle
    )
    .is_none());

    assert!(ApexConeHalfAngle::new(std::f64::consts::FRAC_PI_2).is_none());
}
