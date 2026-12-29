// SPDX-License-Identifier: Apache-2.0

use crate::decode::analytic::equations::ConeEquation;
use crate::decode::feature_history::round::equal_distance_chamfer_setback;
use crate::plane::PlaneEquation;

#[test]
fn equal_distance_chamfer_setback_uses_nearest_forward_parallel_support() {
    let cone = |origin, axis| {
        ConeEquation::new(
            origin,
            axis,
            [0.0, 0.0, 1.0],
            0.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid test cone")
    };
    let cones = [
        cone([10.5, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        cone([-10.5, 0.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    let supports = [
        PlaneEquation {
            origin: [10.0, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
        },
        PlaneEquation {
            origin: [-10.0, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
        },
        PlaneEquation {
            origin: [0.0, 2.0, 0.0],
            normal: [0.0, 1.0, 0.0],
        },
    ];

    assert_eq!(equal_distance_chamfer_setback(&cones, &supports), Some(0.5));

    let mut non_equal = cones;
    let mut origin = non_equal[1].origin();
    origin[0] = -10.25;
    non_equal[1] = ConeEquation::new(
        origin,
        non_equal[1].axis(),
        non_equal[1].ref_direction(),
        non_equal[1].radius(),
        non_equal[1].ratio(),
        non_equal[1].half_angle(),
    )
    .expect("valid test cone");
    assert_eq!(equal_distance_chamfer_setback(&non_equal, &supports), None);
}
