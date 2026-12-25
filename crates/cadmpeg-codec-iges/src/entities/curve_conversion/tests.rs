// SPDX-License-Identifier: Apache-2.0
use super::arc_range;
use std::f64::consts::{FRAC_PI_2, TAU};

#[test]
fn an_arc_starts_in_the_first_turn_and_at_zero_next_to_the_seam() {
    assert_eq!(
        arc_range([-FRAC_PI_2, FRAC_PI_2]),
        Some([3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2])
    );
    assert_eq!(arc_range([-1.0e-15, FRAC_PI_2]), Some([0.0, FRAC_PI_2]));
    assert_eq!(arc_range([-1.0e-15, 1.0e-15]), Some([0.0, TAU]));
}
