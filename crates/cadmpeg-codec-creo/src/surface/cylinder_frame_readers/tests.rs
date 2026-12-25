// SPDX-License-Identifier: Apache-2.0

mod positional;

#[test]
fn coordinate_axis_admission_tolerates_roundoff_only() {
    assert_eq!(super::exact_coordinate_axis([-1.0, 0.0, 0.0]), Some(0));
    assert_eq!(super::exact_coordinate_axis([0.0, 1.0, 0.0]), Some(1));
    assert_eq!(super::exact_coordinate_axis([-1.0, -1.0e-15, 0.0]), Some(0));
    assert_eq!(super::exact_coordinate_axis([0.0, 1.0, 1.0e-12]), Some(1));
    assert_eq!(super::exact_coordinate_axis([-1.0, -1.0e-7, 0.0]), None);
    assert_eq!(super::exact_coordinate_axis([0.5, 0.5, 0.707]), None);
}
