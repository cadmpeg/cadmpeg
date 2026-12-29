// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{band_above, joint, pole_travel, ring_band, unwrap_lane, LoopWalk, RingBand};
use crate::geometry::analytic::{CylinderSurface, PlaneSurface, SphereSurface, TorusSurface};
use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use crate::geometry::{PlacedSurface, SolvedSurfaceGeometry};
use crate::math::{Point2, Point3, Vector3};
use crate::transform::Transform;

const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};
const AXIS: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const REFERENCE: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const U_TURN: [Option<f64>; 2] = [Some(TAU), None];

fn sphere() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(ORIGIN, AXIS, REFERENCE, 2.0).expect("sphere"),
    )
}

fn bilinear_patch(u_periodic: bool) -> SolvedSurfaceGeometry {
    let column = |x: f64| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 1.0, 0.0)];
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 3.0, 3.0], u_periodic),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(vec![column(0.0), column(1.0), column(3.0)], None),
            false,
        )
        .expect("bilinear patch"),
    )
}

fn placed(basis: SolvedSurfaceGeometry) -> SolvedSurfaceGeometry {
    let placement = Transform::affine([
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
    ])
    .expect("translation");
    SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(Box::new(basis), placement).expect("placed surface"),
    )
}

#[test]
fn analytic_and_nurbs_supports_state_their_periodic_axes() {
    let plane = SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(ORIGIN, AXIS, REFERENCE).expect("plane"),
    );
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(ORIGIN, AXIS, REFERENCE, 2.0).expect("cylinder"),
    );
    let torus = SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(ORIGIN, AXIS, REFERENCE, 5.0, 2.0).expect("torus"),
    );
    assert_eq!(plane.parameter_periods(), [None, None]);
    assert_eq!(cylinder.parameter_periods(), [Some(TAU), None]);
    assert_eq!(sphere().parameter_periods(), [Some(TAU), None]);
    assert_eq!(torus.parameter_periods(), [Some(TAU), Some(TAU)]);
    assert_eq!(bilinear_patch(true).parameter_periods(), [Some(3.0), None]);
    assert_eq!(bilinear_patch(false).parameter_periods(), [None, None]);
}

#[test]
fn a_placed_surface_keeps_the_periods_of_its_basis() {
    assert_eq!(placed(sphere()).parameter_periods(), [Some(TAU), None]);
    assert_eq!(
        placed(bilinear_patch(true)).periodic_domains(),
        [Some([0.0, 3.0]), None]
    );
}

#[test]
fn a_joint_moves_only_by_whole_periods() {
    let met = joint([TAU, 1.0], [0.25, 1.5], U_TURN);
    assert_eq!(met.shift, [TAU, 0.0]);
    assert!((met.gap[0] + 0.25).abs() <= 1.0e-12);
    assert_eq!(met.gap[1], -0.5);

    let apart = joint([TAU, 1.0], [0.25, 1.5], [None, None]);
    assert_eq!(apart.shift, [0.0, 0.0]);
    assert_eq!(apart.gap, [TAU - 0.25, -0.5]);
}

#[test]
fn a_lane_goes_on_over_the_seam() {
    let mut lane = [3.0, -3.0, -2.0, 3.0].map(|u| Point2::new(u, 0.0));
    unwrap_lane(U_TURN, &mut lane);
    for (point, expected) in lane.iter().zip([3.0, TAU - 3.0, TAU - 2.0, 3.0]) {
        assert!((point.u - expected).abs() <= 1.0e-12, "{}", point.u);
    }
}

#[test]
fn a_walk_moves_each_use_to_the_end_of_the_one_before_it() {
    let mut walk = LoopWalk::new(U_TURN);
    assert_eq!(walk.closing(), None);
    let uses = [
        [[0.0, 0.0], [PI, 0.0]],
        [[-PI, 0.0], [0.0, 0.0]],
        [[0.0, 0.0], [0.0, 1.0]],
    ];
    let shifts = uses.map(|ends| walk.step(ends).shift[0]);
    assert_eq!(shifts, [0.0, TAU, TAU]);
    let closing = walk.closing().expect("a walk after its first use");
    assert_eq!(closing.shift, [TAU, 0.0]);
    assert_eq!(closing.gap, [0.0, 1.0]);
}

#[test]
fn the_use_after_a_break_keeps_its_place() {
    let mut walk = LoopWalk::new(U_TURN);
    walk.step([[0.0, 0.0], [TAU, 0.0]]);
    walk.break_off();
    assert_eq!(walk.step([[0.0, 1.0], [-1.0, 1.0]]).shift, [0.0, 0.0]);
    assert_eq!(walk.step([[TAU - 1.0, 1.0], [0.0, 1.0]]).shift, [-TAU, 0.0]);
}

#[test]
fn a_use_that_leaves_a_pole_keeps_its_angle() {
    for surface in [sphere(), placed(sphere())] {
        let mut walk = LoopWalk::on(&surface);
        walk.step([[0.0, 0.0], [0.0, FRAC_PI_2]]);
        let leaving = [[5.0, FRAC_PI_2], [5.0, 0.0]];
        assert!(walk.through_pole(leaving));
        let met = walk.step(leaving);
        assert_eq!(met.shift, [0.0, 0.0]);
        assert_eq!(met.gap[0], 0.0);
    }
}

#[test]
fn a_use_from_pole_to_pole_leaves_a_pole() {
    let mut walk = LoopWalk::on(&sphere());
    walk.step([[TAU, -FRAC_PI_2], [TAU, FRAC_PI_2]]);
    let back = [[0.0, FRAC_PI_2], [0.0, -FRAC_PI_2]];
    assert!(walk.through_pole(back));
    assert_eq!(walk.step(back).shift, [0.0, 0.0]);
}

#[test]
fn a_use_along_a_pole_joins_the_uses_beside_it() {
    let mut walk = LoopWalk::on(&sphere());
    walk.step([[0.0, 0.0], [0.0, FRAC_PI_2]]);
    let along = [[TAU, FRAC_PI_2], [TAU - 1.0, FRAC_PI_2]];
    assert!(!walk.through_pole(along));
    assert_eq!(walk.step(along).shift, [-TAU, 0.0]);
    let leaving = [[TAU - 1.0, FRAC_PI_2], [TAU - 1.0, 0.0]];
    assert_eq!(walk.step(leaving).shift, [-TAU, 0.0]);
}

#[test]
fn a_loop_goes_along_a_pole_with_the_face_beside_it() {
    for (upper, reversed, direction, amount) in [
        (true, false, -1.0, TAU - 1.0),
        (false, false, 1.0, 1.0),
        (true, true, 1.0, 1.0),
        (false, true, -1.0, TAU - 1.0),
    ] {
        let (found, length) = pole_travel(0.5, 1.5, upper, reversed);
        assert_eq!(found, direction);
        assert!((length - amount).abs() <= 1.0e-12, "{length}");
        assert_eq!(pole_travel(0.5, 0.5, upper, reversed).1, 0.0);
    }
}

#[test]
fn a_face_lies_on_the_left_of_the_loop_that_turns_around_it() {
    for (axis, forward) in [(0, true), (0, false), (1, true), (1, false)] {
        let mut advance = [0.0; 2];
        advance[axis] = if forward { 1.0 } else { -1.0 };
        let left = [-advance[1], advance[0]];
        let above = left[1 - axis] > 0.0;
        assert_eq!(band_above(axis, forward, false), above);
        assert_eq!(band_above(axis, forward, true), !above);
    }
}

#[test]
fn the_upper_ring_comes_above_the_lower_one_by_at_most_a_period() {
    let slack = 1.0e-9;
    let band = |heights, above| ring_band(heights, above, 4.0, slack);
    let first_below = [Some(true), Some(false)];
    for (heights, turns) in [
        ([1.0, 3.0], 0.0),
        ([3.0, 1.0], 1.0),
        ([2.0, 2.0], 1.0),
        ([2.0, 2.0 + 1.0e-12], 1.0),
        ([2.0, 2.0 - 1.0e-12], 1.0),
        ([2.0, 11.0], -2.0),
        ([2.0, 6.0], 0.0),
    ] {
        assert_eq!(
            band(heights, first_below),
            RingBand::Above { lower: 0, turns },
            "{heights:?}"
        );
    }
}

#[test]
fn one_known_side_of_a_ring_gives_the_other() {
    let above = |lower| RingBand::Above { lower, turns: 0.0 };
    let band = |heights, sides| ring_band(heights, sides, TAU, 1.0e-9);
    assert_eq!(band([1.0, 3.0], [Some(true), None]), above(0));
    assert_eq!(band([1.0, 3.0], [None, Some(false)]), above(0));
    assert_eq!(band([3.0, 1.0], [Some(false), None]), above(1));
    assert_eq!(band([3.0, 1.0], [None, Some(true)]), above(1));
    for side in [true, false] {
        assert_eq!(
            band([1.0, 3.0], [Some(side), Some(side)]),
            RingBand::SameSide
        );
    }
}

#[test]
fn two_rings_of_unknown_sides_bound_a_band_only_at_one_height() {
    let band = |heights| ring_band(heights, [None, None], TAU, 1.0e-9);
    assert_eq!(band([1.0, 3.0]), RingBand::Undecided);
    assert_eq!(
        band([1.0, 1.0]),
        RingBand::Above {
            lower: 0,
            turns: 1.0
        }
    );
    assert_eq!(
        band([1.0, 1.0 + TAU]),
        RingBand::Above {
            lower: 0,
            turns: 0.0
        }
    );
}
