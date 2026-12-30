// SPDX-License-Identifier: Apache-2.0
//! The order of two limit planes over the region of an open profile.
//!
//! The start plane is `z = 0`. The planes cross on a line of the profile
//! plane; "beyond" is the side of that line on which the end plane is lower.

use super::{
    codes, design_errors, limit_normals, square, Member2d, Slot, CUTOUT, EXTRUDE, FRAC_PI_2, XY,
};
use crate::test_support::decode;
use crate::test_support::open_limits::open_limit_document;

type Plane = ([f64; 3], [f64; 3]);

const FLAT: Plane = ([0.0; 3], [0.0, 0.0, 1.0]);
/// `z = 0.75 * (0.03 - x)`, beyond where `x > 0.03`.
const FALLS_IN_X: Plane = ([0.03, 0.0, 0.0], [0.6, 0.0, 0.8]);
/// `z = 0.75 * (y + 0.01)`, beyond where `y < -0.01`.
const RISES_IN_Y: Plane = ([0.0, -0.01, 0.0], [0.0, -0.6, 0.8]);

const LEFT: Slot = Slot::Double(1.0);
const RIGHT: Slot = Slot::Double(2.0);

/// A line in the direction `+y`, whose left is towards `-x`.
fn upright(x: f64) -> Member2d {
    Member2d::Line([x, 0.0, x, 0.02])
}

/// Whether the extent charges the order, and the `x` components of the normals
/// of its start and end planes.
fn read(
    function: &str,
    profiles: &[Vec<Member2d>],
    planes: [Plane; 2],
    side: Slot,
) -> (bool, [f64; 2]) {
    let result = decode(open_limit_document(function, &XY, profiles, planes, side));
    let found = codes(&result);
    assert!(!found.contains(&"feature.extent-unread".to_owned()));
    assert_eq!(design_errors(&result), Vec::<String>::new());
    let charged = found
        .iter()
        .filter(|code| *code == "feature.limit-order-assumed")
        .count();
    assert!(charged <= 1);
    (charged == 1, limit_normals(&result))
}

fn charged(function: &str, profiles: &[Vec<Member2d>], tilted: Plane, side: Slot) -> bool {
    read(function, profiles, [FLAT, tilted], side).0
}

#[test]
fn a_crossing_line_beside_a_line_matters_on_its_own_side() {
    // Beyond where `x < -0.01`: `z = 0.75 * (-0.01 - x)` is below 0 on the line.
    let other_way = ([-0.01, 0.0, 0.0], [0.6, 0.0, 0.8]);
    for function in [CUTOUT, EXTRUDE, crate::feature_list::SHEET_CUTOUT_FUNCTION] {
        for (tilted, side, normals, expected) in [
            (FALLS_IN_X, LEFT, [0.0, 0.6], false),
            (FALLS_IN_X, RIGHT, [0.0, 0.6], true),
            (other_way, LEFT, [0.6, 0.0], true),
            (other_way, RIGHT, [0.6, 0.0], false),
        ] {
            for planes in [[FLAT, tilted], [tilted, FLAT]] {
                assert_eq!(
                    read(function, &[vec![upright(0.01)]], planes, side),
                    (expected, normals)
                );
            }
        }
    }
}

#[test]
fn a_reversed_line_exchanges_the_sides() {
    let down = vec![Member2d::Line([0.01, 0.02, 0.01, 0.0])];
    assert!(charged(
        CUTOUT,
        std::slice::from_ref(&down),
        FALLS_IN_X,
        LEFT
    ));
    assert!(!charged(CUTOUT, &[down], FALLS_IN_X, RIGHT));
}

#[test]
fn parallel_planes_keep_one_order_for_each_open_profile() {
    let above = ([0.0, 0.0, 0.02], [0.0, 0.0, 1.0]);
    let arc = Member2d::Arc([0.0, 0.0, 0.01, -FRAC_PI_2, FRAC_PI_2]);
    for member in [upright(0.01), arc] {
        for side in [LEFT, RIGHT, Slot::Empty] {
            assert!(!charged(CUTOUT, &[vec![member]], above, side));
        }
    }
}

#[test]
fn a_crossing_line_that_meets_only_the_extension_matters_on_both_sides() {
    let along = vec![Member2d::Line([0.0, 0.0, 0.01, 0.0])];
    for side in [LEFT, RIGHT] {
        assert_eq!(
            read(
                CUTOUT,
                std::slice::from_ref(&along),
                [FLAT, FALLS_IN_X],
                side
            ),
            (true, [0.0, 0.6])
        );
    }
}

#[test]
fn planes_that_cross_on_an_open_curve_keep_their_stored_order() {
    let along = vec![Member2d::Line([0.02, 0.0, 0.04, 0.0])];
    for (planes, normals) in [
        ([FLAT, FALLS_IN_X], [0.0, 0.6]),
        ([FALLS_IN_X, FLAT], [0.6, 0.0]),
    ] {
        for side in [LEFT, RIGHT] {
            assert_eq!(
                read(CUTOUT, std::slice::from_ref(&along), planes, side),
                (true, normals)
            );
        }
    }
}

#[test]
fn the_unsettled_extension_of_an_arc_leaves_the_order_assumed() {
    let arc = vec![Member2d::Arc([0.0, 0.0, 0.01, -FRAC_PI_2, FRAC_PI_2])];
    for side in [LEFT, RIGHT] {
        assert_eq!(
            read(CUTOUT, std::slice::from_ref(&arc), [FLAT, FALLS_IN_X], side),
            (true, [0.0, 0.6])
        );
    }
}

#[test]
fn an_l_shaped_chain_uses_both_extensions() {
    const THIRD: f64 = 1.0 / 3.0;
    // The walk goes down and then towards `+x`: its left is the inner corner.
    let ell = vec![
        Member2d::Line([0.0, 0.02, 0.0, 0.0]),
        Member2d::Line([0.0, 0.0, 0.02, 0.0]),
    ];
    // `z = 2 * (x + y + 0.02)`, beyond at the outer side of the corner.
    let outer = ([-0.01, -0.01, 0.0], [-2.0 * THIRD, -2.0 * THIRD, THIRD]);
    // `z = 2 * (0.1 - x - y)`, beyond where both extensions go.
    let inner = ([0.05, 0.05, 0.0], [2.0 * THIRD, 2.0 * THIRD, THIRD]);
    for (tilted, side, expected) in [
        (outer, LEFT, false),
        (outer, RIGHT, true),
        (inner, LEFT, true),
        (inner, RIGHT, true),
    ] {
        assert_eq!(
            charged(CUTOUT, std::slice::from_ref(&ell), tilted, side),
            expected
        );
    }
}

#[test]
fn a_first_member_that_starts_at_a_joint_turns_the_walk() {
    // The walk goes towards `-x` and then up: its left is the outer side.
    let ell = vec![
        Member2d::Line([0.0, 0.0, 0.02, 0.0]),
        Member2d::Line([0.0, 0.02, 0.0, 0.0]),
    ];
    // `z = 0.75 * (y + 0.01)` is lower on the outer side only.
    for (side, expected) in [(LEFT, true), (RIGHT, false)] {
        assert_eq!(
            charged(CUTOUT, std::slice::from_ref(&ell), RISES_IN_Y, side),
            expected
        );
    }
}

#[test]
fn an_arc_between_two_lines_keeps_the_order_on_its_inner_side() {
    // The walk goes towards `+x`, around the arc and back: its left is the
    // inner side, and the crossing line lies past the arc.
    for arc in [
        Member2d::DirectedArc([0.0, 0.0, 0.01, -FRAC_PI_2, FRAC_PI_2], 1),
        Member2d::DirectedArc([0.0, 0.0, 0.01, FRAC_PI_2, -FRAC_PI_2], 0),
    ] {
        let chain = vec![
            Member2d::Line([-0.02, -0.01, 0.0, -0.01]),
            arc,
            Member2d::Line([0.0, 0.01, -0.02, 0.01]),
        ];
        for (side, expected) in [(LEFT, false), (RIGHT, true)] {
            assert_eq!(
                read(
                    CUTOUT,
                    std::slice::from_ref(&chain),
                    [FLAT, FALLS_IN_X],
                    side
                ),
                (expected, [0.0, 0.6])
            );
        }
    }
}

/// Three lines that go down, towards `+x` and up again; the ends of the two
/// legs lean towards each other by `lean`. The inner side is on the left.
fn channel(lean: f64) -> [Member2d; 3] {
    [
        Member2d::Line([lean, 0.02, 0.0, 0.0]),
        Member2d::Line([0.0, 0.0, 0.02, 0.0]),
        Member2d::Line([0.02, 0.0, 0.02 - lean, 0.02]),
    ]
}

#[test]
fn a_channel_keeps_the_order_on_its_inner_side() {
    for (lean, left, right) in [
        (0.0, false, true),
        (-0.005, false, true),
        // The extensions cross, so the region is not settled.
        (0.005, true, true),
    ] {
        let members = channel(lean).to_vec();
        let charged = |side| charged(CUTOUT, std::slice::from_ref(&members), RISES_IN_Y, side);
        assert_eq!([charged(LEFT), charged(RIGHT)], [left, right]);
    }
}

#[test]
fn an_assumed_or_unread_side_counts_as_both_sides() {
    let [first, base, last] = channel(0.0);
    // The first listed member joins the others at both ends.
    let inside = vec![base, first, last];
    for side in [LEFT, RIGHT] {
        assert!(charged(
            CUTOUT,
            std::slice::from_ref(&inside),
            RISES_IN_Y,
            side
        ));
    }
    for side in [Slot::Empty, Slot::Double(7.0)] {
        assert_eq!(
            read(CUTOUT, &[vec![upright(0.01)]], [FLAT, FALLS_IN_X], side),
            (true, [0.0, 0.6])
        );
    }
}

#[test]
fn several_open_chains_each_keep_the_order() {
    let together = [vec![upright(0.0), upright(0.01)]];
    let apart = [vec![upright(0.0)], vec![upright(0.01)]];
    let mixed = [square(), vec![upright(0.02)]];
    for (function, profiles, side, expected) in [
        (CUTOUT, &together[..], LEFT, false),
        (CUTOUT, &together[..], RIGHT, true),
        // Several open profiles of a cutout remove their left for both values.
        (CUTOUT, &apart[..], LEFT, false),
        (CUTOUT, &apart[..], RIGHT, false),
        // The material of several chains of a protrusion is an assumption.
        (EXTRUDE, &together[..], LEFT, true),
        (EXTRUDE, &apart[..], LEFT, true),
        (CUTOUT, &mixed[..], LEFT, false),
        (CUTOUT, &mixed[..], RIGHT, true),
    ] {
        assert_eq!(
            read(function, profiles, [FLAT, FALLS_IN_X], side),
            (expected, [0.0, 0.6])
        );
    }
}

#[test]
fn a_closed_profile_needs_only_its_curves() {
    for side in [LEFT, RIGHT, Slot::Empty] {
        assert_eq!(
            read(CUTOUT, &[square()], [FLAT, FALLS_IN_X], side),
            (false, [0.0, 0.6])
        );
    }
}
