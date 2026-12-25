// SPDX-License-Identifier: Apache-2.0

mod chamfer;

#[test]
fn slot_fillet_cylinder_skips_parallel_midplane_candidates() {
    let cylinder = {
        super::slot_fillet_cylinder(
            [
                crate::decode::analytic::equations::PlaneEquation {
                    origin: [0.0, -2.0, 0.0],
                    normal: [0.0, 1.0, 0.0],
                },
                crate::decode::analytic::equations::PlaneEquation {
                    origin: [0.0, 3.0, 0.0],
                    normal: [0.0, 1.0, 0.0],
                },
            ],
            &[
                crate::decode::analytic::equations::PlaneEquation {
                    origin: [-9.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                },
                crate::decode::analytic::equations::PlaneEquation {
                    origin: [-8.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                },
                crate::decode::analytic::equations::PlaneEquation {
                    origin: [-9.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                },
                crate::decode::analytic::equations::PlaneEquation {
                    origin: [-8.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                },
                crate::decode::analytic::equations::PlaneEquation {
                    origin: [0.0, 0.0, -7.0],
                    normal: [0.0, 0.0, 1.0],
                },
                crate::decode::analytic::equations::PlaneEquation {
                    origin: [0.0, 0.0, -6.0],
                    normal: [0.0, 0.0, 1.0],
                },
            ],
        )
    }
    .expect("compute the slot fillet cylinder");

    assert_eq!(cylinder.origin, [-8.5, -2.0, -6.5]);
    assert_eq!(cylinder.radius, 0.5);
}

#[test]
fn supports_closer_than_their_coordinates_resolve_are_one_plane() {
    use crate::decode::analytic::equations::PlaneEquation;
    let plane = |origin, normal| PlaneEquation { origin, normal };
    let caps = [
        plane([0., 0., 0.], [0., 0., 1.]),
        plane([0., 0., 1.], [0., 0., 1.]),
    ];
    for (offset, radius) in [(0., Some(2.5e-4)), (1e6, None)] {
        let supports = [
            plane([offset, 0., 0.], [1., 0., 0.]),
            plane([offset + 5e-4, 0., 0.], [1., 0., 0.]),
            plane([0., -2.5e-4, 0.], [0., 1., 0.]),
            plane([0., 2.5e-4, 0.], [0., 1., 0.]),
        ];
        let cylinder = super::slot_fillet_cylinder(caps, &supports);
        assert_eq!(cylinder.map(|cylinder| cylinder.radius), radius);
    }
}

#[test]
fn numerical_followup_slot_requires_one_tangent_radius() {
    use crate::decode::analytic::equations::PlaneEquation;
    let plane = |origin, normal| PlaneEquation { origin, normal };
    let caps = [
        plane([0., 0., 0.], [0., 0., 1.]),
        plane([0., 0., 1.], [0., 0., 1.]),
    ];
    for radius in [1e-8, 1.0] {
        for ratio in [1., 1.05] {
            let supports = [
                plane([-radius, 0., 0.], [1., 0., 0.]),
                plane([radius, 0., 0.], [1., 0., 0.]),
                plane([0., -ratio * radius, 0.], [0., 1., 0.]),
                plane([0., ratio * radius, 0.], [0., 1., 0.]),
            ];
            let result = super::slot_fillet_cylinder(caps, &supports);
            assert_eq!(result.is_some(), ratio == 1.);
        }
    }
}
