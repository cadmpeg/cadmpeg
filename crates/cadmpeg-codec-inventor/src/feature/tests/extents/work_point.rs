// SPDX-License-Identifier: Apache-2.0
//! Work-point extrusion targets.

use super::*;

#[test]
fn work_point_plane_follows_the_placed_profile_and_reversed_travel() {
    for reverse in [false, true] {
        let z = if reverse { -2.0 } else { 3.0 };
        let feature = placed_extent_extrusion(
            7,
            false,
            &[(25, 24), (3, 20)],
            vec![
                work_point(24, [4.0, 5.0, z]),
                test_property(
                    20,
                    PmDcFeaturePropertyKind::Boolean {
                        name: String::new(),
                        name_value: 0,
                        value: reverse,
                    },
                ),
            ],
            [
                [0.0, -1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 2.0],
                [0.0, 0.0, 1.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            |_| {},
            |source, label, index, projected| {
                let definition = projected.expect("projected");
                let (extent, _) = extrude_definition(definition);
                let Extent::One(side) = extent else {
                    panic!("extrusion")
                };
                let Termination::ToPlane(target) = &side.termination else {
                    panic!("plane")
                };
                let plane = &target.plane;
                let native = &target.native;
                assert_eq!(
                    plane.origin.get(),
                    Point3::new(40.0, 50.0, z * crate::units::MM_PER_CM)
                );
                assert_eq!(
                    *plane.normal.as_raw(),
                    Vector3::new(0.0, 0.0, if reverse { -1.0 } else { 1.0 })
                );
                assert_eq!(*plane.u_axis.as_raw(), Vector3::new(0.0, 1.0, 0.0));
                assert_eq!(native.as_str(), work_point(24, [4.0, 5.0, z]).id().as_str());
                assert!(operands_state(index, source, label, definition));
            },
        );
        assert!(feature.is_some());
    }
}

#[test]
fn work_point_extent_refuse_an_indeterminate_travel_distance() {
    assert!(placed_extent_extrusion(
        7,
        false,
        &POINT_SLOTS,
        vec![work_point(24, [1.0e307, 0.0, -1.0])],
        [
            [1.0, 0.0, 0.0, -1.0e307],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        |_| {},
        |_, _, _, projected| assert!(projected.is_none()),
    )
    .is_none());
}
