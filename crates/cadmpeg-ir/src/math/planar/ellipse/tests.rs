// SPDX-License-Identifier: Apache-2.0
use super::*;

const EPS_PARAMETER: f64 = 1.0e-9;

#[test]
fn the_parameter_is_that_of_the_nearest_point() {
    // The major axis runs along (0.6, 0.8), and the normal at the parameter t
    // runs along (cos t / a, sin t / b).
    let (center, major) = (Point2::new(3.0, -2.0), [0.6, 0.8]);
    let at = |x: f64, y: f64| {
        Point2::new(
            center.u + x * major[0] - y * major[1],
            center.v + x * major[1] + y * major[0],
        )
    };
    for radii in [[7.0, 7.0], [7.0, 4.0], [7.0, 0.1]] {
        for stated in [0.0, 0.01, 0.8, 1.5, 3.0, 4.0, 6.2] {
            let (sin, cos) = f64::sin_cos(stated);
            let normal = [cos / radii[0], sin / radii[1]];
            let length = normal[0].hypot(normal[1]);
            for (offset, held) in [
                (0.0, true),
                (9.0e-7, true),
                (-9.0e-7, true),
                (1.1e-6, false),
            ] {
                let point = at(
                    radii[0] * cos + offset * normal[0] / length,
                    radii[1] * sin + offset * normal[1] / length,
                );
                let found = parameter(point, center, major, radii, 1.0e-6);
                assert_eq!(found.is_some(), held, "{radii:?} at {stated} by {offset}");
                assert!(found.is_none_or(|found| {
                    let gap = (found - stated + EPS_PARAMETER).rem_euclid(TAU);
                    gap <= 2.0 * EPS_PARAMETER
                }));
            }
        }
    }
}

#[test]
fn the_speed_is_the_length_of_the_derivative() {
    assert_eq!(speed([7.0, 4.0], 0.0), 4.0);
    let quarter = std::f64::consts::FRAC_PI_2;
    assert!((speed([7.0, 4.0], quarter) - 7.0).abs() <= EPS_PARAMETER);
}
