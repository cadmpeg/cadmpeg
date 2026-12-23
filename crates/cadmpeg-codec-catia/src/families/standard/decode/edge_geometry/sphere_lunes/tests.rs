// SPDX-License-Identifier: Apache-2.0
//! Meridians that the boxes of two sphere faces state.

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::FinitePoint3;

use super::common_meridian;
use crate::families::standard::records::StandardFaceBounds;

const CENTER: Point3 = Point3 {
    x: 3.0,
    y: -1.0,
    z: 2.0,
};
const RADIUS: f64 = 2.0;
const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};

/// The box from `low` to `high` in radii about the center.
fn bounds(low: [f64; 3], high: [f64; 3]) -> StandardFaceBounds {
    let center = [CENTER.x, CENTER.y, CENTER.z];
    StandardFaceBounds {
        aabb_center: [0, 1, 2].map(|axis| {
            let middle = 0.5 * RADIUS * (low[axis] + high[axis]);
            FiniteReal::new(center[axis] + middle).expect("center")
        }),
        aabb_half_extents: [0, 1, 2].map(|axis| {
            NonNegativeLength::new(0.5 * RADIUS * (high[axis] - low[axis])).expect("extent")
        }),
        sphere_center: center.map(|value| FiniteReal::new(value).expect("center")),
        sphere_radius: NonNegativeLength::new(RADIUS).expect("radius"),
    }
}

fn great_circle(radius: f64) -> (FinitePoint3, PositiveLength) {
    (
        FinitePoint3::new(CENTER).expect("center"),
        PositiveLength::new(radius).expect("radius"),
    )
}

fn meridian(boxes: [StandardFaceBounds; 2], pole: Vector3) -> Option<CircleCurve> {
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(CENTER, Z, X, RADIUS).expect("sphere"),
    ));
    common_meridian(
        great_circle(RADIUS),
        [Some(&sphere); 2],
        &boxes.map(Some),
        [RADIUS, -RADIUS].map(|reach| CENTER.translated(pole, reach)),
    )
}

/// The direction of the middle of the half circle.
fn middle(circle: &CircleCurve) -> Vector3 {
    circle
        .frame()
        .axis()
        .as_raw()
        .cross(*circle.frame().reference().as_raw())
}

#[test]
fn two_quarter_spheres_share_the_meridian_between_their_boxes() {
    let boxes = [
        bounds([0.0, 0.0, -1.0], [1.0, 1.0, 1.0]),
        bounds([-1.0, 0.0, -1.0], [0.0, 1.0, 1.0]),
    ];
    for boxes in [boxes, [boxes[1], boxes[0]]] {
        let circle = meridian(boxes, Z).expect("meridian");
        assert!((*circle.frame().reference().as_raw() - Z).norm() < 1.0e-9);
        assert!((middle(&circle) - Vector3::new(0.0, 1.0, 0.0)).norm() < 1.0e-3);
        assert_eq!(circle.center().get(), CENTER);
    }
}

#[test]
fn a_meridian_between_the_coordinate_planes_comes_from_the_box_sides() {
    let half = FRAC_1_SQRT_2;
    let circle = meridian(
        [
            bounds([-half, 0.0, -1.0], [half, 1.0, 1.0]),
            bounds([-1.0, -half, -1.0], [0.0, half, 1.0]),
        ],
        Z,
    )
    .expect("meridian");
    assert!((middle(&circle) - Vector3::new(-half, half, 0.0)).norm() < 1.0e-5);
}

#[test]
fn the_poles_can_lie_on_any_axis() {
    let circle = meridian(
        [
            bounds([-1.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
            bounds([-1.0, 0.0, -1.0], [1.0, 1.0, 0.0]),
        ],
        X,
    )
    .expect("meridian");
    assert!((middle(&circle) - Vector3::new(0.0, 1.0, 0.0)).norm() < 1.0e-3);
}

#[test]
fn boxes_that_fix_no_single_meridian_state_no_curve() {
    let whole = bounds([-1.0; 3], [1.0; 3]);
    let quarter = bounds([0.0, 0.0, -1.0], [1.0, 1.0, 1.0]);
    let opposite = bounds([-1.0, -1.0, -1.0], [0.0, 0.0, 1.0]);
    let halves = [
        bounds([-1.0, 0.0, -1.0], [1.0, 1.0, 1.0]),
        bounds([-1.0, -1.0, -1.0], [1.0, 0.0, 1.0]),
    ];
    for boxes in [[whole, quarter], [quarter, opposite], halves] {
        assert!(meridian(boxes, Z).is_none());
    }
}

#[test]
fn a_small_circle_or_vertices_that_are_not_poles_state_no_curve() {
    let quarter = bounds([0.0, 0.0, -1.0], [1.0, 1.0, 1.0]);
    let next = bounds([-1.0, 0.0, -1.0], [0.0, 1.0, 1.0]);
    let tilt = 0.25 * PI;
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(CENTER, Z, X, RADIUS).expect("sphere"),
    ));
    let ends = [
        CENTER.translated(Z, RADIUS),
        CENTER.translated(Vector3::new(tilt.sin(), 0.0, -tilt.cos()), RADIUS),
    ];
    let state = |radius, ends| {
        common_meridian(
            great_circle(radius),
            [Some(&sphere); 2],
            &[Some(quarter), Some(next)],
            ends,
        )
    };
    assert!(state(RADIUS, ends).is_none());
    let poles = [RADIUS, -RADIUS].map(|reach| CENTER.translated(Z, reach));
    assert!(state(RADIUS, poles).is_some());
    assert!(state(0.5 * RADIUS, poles).is_none());
}
