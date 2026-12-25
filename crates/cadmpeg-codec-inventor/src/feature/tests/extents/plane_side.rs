// SPDX-License-Identifier: Apache-2.0
//! The side an extent-7 extrusion takes from its terminating plane.

use super::surface::{add_profile_members, Member, Shape};
use super::*;

fn assert_normal_sense(operation: &Operation, expected: Option<bool>) {
    let Operation::Extrude { profile_normal, .. } = operation else {
        panic!("not an extrusion")
    };
    assert_eq!(*profile_normal, expected);
}

/// Slot 3, a true reverse Boolean.
fn reverse_boolean() -> Vec<PmDcFeatureProperty> {
    vec![test_property(
        4,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: true,
        },
    )]
}

/// A to-plane solid extrusion whose terminating plane states no side.
const ASSUMED_SIDE: ExtentCase = ExtentCase {
    output: Output::Solid,
    operation: 3,
    extent: 7,
    symmetric: false,
    solid_input: SolidInput::None,
    plane_side_assumed: true,
    slot_count: 30,
    closed_spline: false,
};

#[test]
fn extent_to_plane_travels_towards_the_terminating_plane() {
    // The plane lies 5 mm ahead of the profile plane.
    let ahead = extent_extrusion(7, false, &[(11, 40)], Vec::new()).expect("plane ahead");
    assert_normal_sense(&ahead, Some(false));
    // The same plane with a true reverse Boolean: the plane states the side.
    let ahead_reversed = extent_extrusion(7, false, &[(11, 40)], reverse_boolean())
        .expect("plane ahead under a reverse Boolean");
    assert_normal_sense(&ahead_reversed, Some(false));
    // The plane lies 5 mm behind the profile plane.
    let behind = extent_extrusion(7, false, &[(11, 42)], Vec::new()).expect("plane behind");
    assert_normal_sense(&behind, Some(true));
    let behind_reversed = extent_extrusion(7, false, &[(11, 42)], reverse_boolean())
        .expect("plane behind under a reverse Boolean");
    assert_normal_sense(&behind_reversed, Some(true));
}

#[test]
fn extent_to_plane_without_a_side_keeps_the_reverse_boolean() {
    // The plane runs through the profile origin, so it states no side.
    let feature = build_extent_extrusion(
        ASSUMED_SIDE,
        &[(11, 43)],
        reverse_boolean(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, projected| {
            assert_normal_sense(
                projected.expect("plane through the profile origin"),
                Some(true),
            );
        },
    );
    assert!(feature.is_some());
}

#[test]
fn extent_to_plane_slanted_keeps_the_stored_direction_with_a_loss() {
    // The terminating plane is not perpendicular to the travel, so its
    // position states no side: the stored direction supplies the travel.
    let feature = build_extent_extrusion(
        ASSUMED_SIDE,
        &[(11, 44)],
        Vec::new(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, projected| {
            assert_normal_sense(projected.expect("slanted terminating plane"), Some(false));
        },
    );
    assert!(feature.is_some());
}

#[test]
fn extent_to_plane_slanted_takes_its_side_from_the_profile_curves() {
    // The line along the travel +z through the profile point (x, y, 0) meets
    // the plane at z = y + 25 mm.
    let towards = |start: f64, end: f64, plane_side_assumed: bool, reversed: bool| {
        let line = Member::profile(Shape::Line([0.0, start], [10.0, end]));
        let feature = build_extent_extrusion(
            ExtentCase {
                plane_side_assumed,
                ..ASSUMED_SIDE
            },
            &[(11, 44)],
            Vec::new(),
            IDENTITY_MATRIX,
            |index| add_profile_members(index, &[line], false),
            |_, _, _, projected| {
                assert_normal_sense(projected.expect("slanted plane"), Some(reversed));
            },
        );
        assert!(feature.is_some());
    };
    // The whole profile lies before the plane, or behind it.
    towards(0.0, 0.0, false, false);
    towards(-100.0, -100.0, false, true);
    // The plane cuts the profile and states no side.
    towards(-100.0, 100.0, true, false);
}

#[test]
fn extent_to_plane_reads_the_side_from_the_direction_of_the_normal() {
    // The stored axes are not square to each other, and their cross product is
    // along the travel: the plane is perpendicular to it, 5 mm behind the
    // profile plane.
    let skewed = extent_extrusion(7, false, &[(11, 45)], Vec::new()).expect("skewed axes");
    assert_normal_sense(&skewed, Some(true));
    // The normal is 45 degrees from the travel. The stored axes give it a
    // component of 1 along the travel.
    let feature = build_extent_extrusion(
        ASSUMED_SIDE,
        &[(11, 46)],
        Vec::new(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, projected| {
            assert_normal_sense(projected.expect("slanted terminating plane"), Some(false));
        },
    );
    assert!(feature.is_some());
}
