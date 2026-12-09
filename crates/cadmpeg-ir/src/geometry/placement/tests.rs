// SPDX-License-Identifier: Apache-2.0
//! Unit tests for carrier placement.

use super::{composed, placed_curve, placed_pcurve, placed_surface};
use crate::geometry::analytic::{CircleCurve, TorusSurface};
use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::math::{Point2, Point3, Vector3};
use crate::transform::{Transform, Transform2};

/// A quarter turn about +Z followed by the translation `(10, 20, 30)`.
fn quarter_turn() -> Transform {
    Transform::affine([
        [0.0, -1.0, 0.0, 10.0],
        [1.0, 0.0, 0.0, 20.0],
        [0.0, 0.0, 1.0, 30.0],
    ])
    .expect("a finite placement")
}

/// The scaling `x -> 2x`.
fn stretch() -> Transform {
    Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("a finite placement")
}

#[test]
fn a_rigid_placement_keeps_the_torus_parameter_frame_sense() {
    let torus = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
        1.0,
    )
    .expect("a torus");
    let reversed = TorusSurface::with_parameter_frame_reversed(
        torus.center(),
        *torus.frame(),
        torus.major_radius(),
        torus.minor_radius(),
        true,
    );
    let Some(SolvedSurfaceGeometry::Torus(placed)) =
        placed_surface(quarter_turn(), &SolvedSurfaceGeometry::Torus(reversed))
    else {
        panic!("a rigid placement places the torus");
    };
    assert!(placed.parameter_frame_reversed());
    assert_eq!(placed.center().get(), Point3::new(10.0, 20.0, 30.0));
}

#[test]
fn a_stretched_circle_is_not_placed() {
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("a circle");
    assert_eq!(
        placed_curve(stretch(), &SolvedCurveGeometry::Circle(circle)),
        None
    );
}

#[test]
fn placements_compose_outermost_first() {
    let turn = quarter_turn();
    let scale = stretch();
    let chained = composed(&[&turn, &scale]).expect("a finite composition");
    let point = chained
        .apply_point(Point3::new(1.0, 0.0, 0.0))
        .expect("a finite point")
        .get();
    assert_eq!(point, Point3::new(10.0, 22.0, 30.0));
}

#[test]
fn an_affine_map_places_a_line_pcurve() {
    let line =
        LinePcurve::try_new(Point2::new(1.0, 0.0), Point2::new(0.0, 1.0)).expect("a line pcurve");
    let map = Transform2::affine([[2.0, 0.0, 1.0], [0.0, 3.0, 0.0]]).expect("a finite map");
    let Some(PcurveGeometry::Line(placed)) = placed_pcurve(map, &PcurveGeometry::Line(line)) else {
        panic!("an affine map places a line pcurve");
    };
    assert_eq!(placed.origin().get(), Point2::new(3.0, 0.0));
    assert_eq!(*placed.direction().as_raw(), Point2::new(0.0, 3.0));
}
