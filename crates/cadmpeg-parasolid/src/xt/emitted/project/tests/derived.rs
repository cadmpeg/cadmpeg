// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the derived projection passes.

use super::super::sphere_latitude;

#[test]
fn sphere_latitude_refuses_a_circle_plane_beyond_the_pole() {
    use std::f64::consts::FRAC_PI_2;
    // Planes the sphere carries: the equator and the pole.
    assert_eq!(sphere_latitude(0.0, 2.0), Some(0.0));
    assert_eq!(sphere_latitude(2.0, 2.0), Some(FRAC_PI_2));
    // The rounding the radius match admits reaches the pole and no further.
    assert_eq!(sphere_latitude(2.0 + 1.0e-9, 2.0), Some(FRAC_PI_2));
    // A plane beyond that band states a circle on another sphere. The
    // radius match alone admits it, because a circle radius near zero
    // matches the saturated `sqrt(radius^2 - height^2)`.
    assert_eq!(sphere_latitude(2.1, 2.0), None);
    // A signed radius keeps the signed ratio.
    assert_eq!(sphere_latitude(2.0, -2.0), Some(-FRAC_PI_2));
}
