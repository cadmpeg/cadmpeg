// SPDX-License-Identifier: Apache-2.0
//! Unit tests for carrier placement.

use super::{composed, placed_curve, placed_pcurve, placed_plane, placed_surface};
use crate::geometry::analytic::{CircleCurve, LineCurve, PlaneSurface, TorusSurface};
use crate::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, LinePcurve, PcurveGeometry, TrimmedPcurve,
};
use crate::geometry::{PlacedCurve, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::math::{Point2, Point3, Vector3};
use crate::transform::{Transform, Transform2};

fn quarter_turn() -> Transform {
    crate::test_support::quarter_turn_z(10.0, 20.0, 30.0)
}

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
    let chained = composed([&turn, &scale]).expect("a finite composition");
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

#[test]
fn an_affine_map_places_the_basis_of_a_trimmed_pcurve() {
    let line =
        LinePcurve::try_new(Point2::new(1.0, 0.0), Point2::new(0.0, 1.0)).expect("a line pcurve");
    let trimmed = TrimmedPcurve::try_new([2.0, 5.0], false, Box::new(PcurveGeometry::Line(line)))
        .expect("a trimmed line");
    let map = Transform2::affine([[1.0, 0.0, 0.0], [0.0, 10.0, 0.0]]).expect("affine");
    let Some(PcurveGeometry::Trimmed(placed)) =
        placed_pcurve(map, &PcurveGeometry::Trimmed(trimmed))
    else {
        panic!("an affine map places a trimmed line");
    };
    assert_eq!(placed.parameter_range().endpoints(), [2.0, 5.0]);
    assert!(!placed.same_sense());
    let PcurveGeometry::Line(line) = placed.basis() else {
        panic!("the basis stays a line");
    };
    assert_eq!(line.origin().get(), Point2::new(1.0, 0.0));
    assert_eq!(*line.direction().as_raw(), Point2::new(0.0, 10.0));
}

#[test]
fn a_similarity_that_keeps_the_sense_of_a_turn_scales_a_conic_pcurve() {
    let ellipse = PcurveGeometry::Ellipse(
        EllipsePcurve::try_new(
            Point2::new(1.0, 2.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            3.0,
            2.0,
        )
        .expect("an ellipse pcurve"),
    );
    let turned = Transform2::affine([[0.0, -10.0, 5.0], [10.0, 0.0, -1.0]]).expect("affine");
    let Some(PcurveGeometry::Ellipse(placed)) = placed_pcurve(turned, &ellipse) else {
        panic!("a similarity places an ellipse pcurve");
    };
    assert_eq!(placed.center().get(), Point2::new(-15.0, 9.0));
    assert_eq!(placed.x_axis().get(), Point2::new(0.0, 1.0));
    assert_eq!(placed.y_axis().get(), Point2::new(-1.0, 0.0));
    assert_eq!(placed.major_radius().get(), 30.0);
    assert_eq!(placed.minor_radius().get(), 20.0);
}

#[test]
fn a_reflection_and_a_stretch_do_not_place_a_conic_pcurve() {
    let circle = PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            1.0,
        )
        .expect("a circle pcurve"),
    );
    for rows in [
        [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
        [[1.0, 0.5, 0.0], [0.0, 1.0, 0.0]],
    ] {
        let map = Transform2::affine(rows).expect("affine");
        assert!(placed_pcurve(map, &circle).is_none(), "{rows:?}");
    }
}

#[test]
fn every_placement_of_a_plane_applies_from_the_inside_out() {
    let plane = SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .expect("a plane"),
    );
    let up = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 2.0],
    ])
    .expect("affine");
    let turn = Transform::affine([
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("affine");
    let turned = SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(Box::new(plane.clone()), turn).expect("placed"),
    );
    let lifted = SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(Box::new(turned), up).expect("placed"),
    );
    assert_eq!(lifted.placements().collect::<Vec<_>>(), [&up, &turn]);
    assert_eq!(lifted.unplaced(), &plane);
    let shown = lifted.flattened().expect("placed plane");
    let SolvedSurfaceGeometry::Plane(plane) = shown.as_ref() else {
        panic!("{shown:?}")
    };
    assert_eq!(plane.origin().get(), Point3::new(0.0, 1.0, 2.0));
    assert_eq!(*plane.frame().axis().as_raw(), Vector3::new(0.0, 1.0, 0.0));
}

#[test]
fn the_image_of_a_plane_holds_the_image_of_each_of_its_points() {
    let plane = PlaneSurface::try_new(
        Point3::new(1.0, -2.0, 3.0),
        Vector3::new(0.6, 0.0, 0.8),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .expect("a plane");
    let at = |plane: &PlaneSurface, uv: Point2| {
        plane
            .origin()
            .get()
            .translated(*plane.frame().reference().as_raw(), uv.u)
            .translated(*plane.frame().binormal().as_raw(), uv.v)
    };
    for linear in [
        [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]],
        [[1.0, 0.5, 0.0], [0.0, 3.0, 0.25], [0.0, 0.0, -1.0]],
    ] {
        let [x, y, z] = linear;
        let transform = Transform::affine([
            [x[0], x[1], x[2], 5.0],
            [y[0], y[1], y[2], -7.0],
            [z[0], z[1], z[2], 11.0],
        ])
        .expect("a finite placement");
        let (image, chart) = placed_plane(transform, &plane).expect("an image");
        for uv in [
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 2.0),
            Point2::new(-3.0, 0.5),
        ] {
            let moved = transform
                .apply_point(at(&plane, uv))
                .expect("a finite point")
                .get();
            let gap = moved.distance(at(&image, chart.apply_point(uv)));
            assert!(gap < 1.0e-13, "{gap}");
        }
    }
}

#[test]
fn a_motion_that_is_rigid_within_its_tolerance_places_a_line() {
    let drift = 1.0 + 3.0e-10;
    let placement = Transform::affine([
        [drift, 0.0, 0.0, 0.0],
        [0.0, drift, 0.0, 0.0],
        [0.0, 0.0, drift, 0.0],
    ])
    .expect("a finite placement");
    assert!(placement.is_proper_rigid());
    let long = 1.0 + 9.0e-10;
    let line = LineCurve::try_new(Point3::new(1.0, 0.0, 0.0), Vector3::new(long, 0.0, 0.0))
        .expect("a line");
    let Some(SolvedCurveGeometry::Line(placed)) =
        placed_curve(placement, &SolvedCurveGeometry::Line(line))
    else {
        panic!("a rigid placement places a line");
    };
    assert_eq!(*placed.direction().as_raw(), Vector3::new(1.0, 0.0, 0.0));
}

#[test]
fn nested_2d_pcurve_placement_cancels_large_terms_without_overflow() {
    use crate::geometry::pcurve::PlacedPcurve;

    let outer = Transform2::affine([[1.0e200, 1.0e200, 0.0], [0.0, 1.0, 0.0]]).expect("outer");
    let inner = Transform2::affine([[1.0e200, 0.0, 0.0], [-1.0e200, 1.0, 0.0]]).expect("inner");
    let line = LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(0.0, 1.0)).expect("line");
    let placed = PcurveGeometry::Transformed(
        PlacedPcurve::try_new(Box::new(PcurveGeometry::Line(line)), inner).expect("placed"),
    );
    let Some(PcurveGeometry::Line(out)) = placed_pcurve(outer, &placed) else {
        panic!("canceling products must compose to a finite Transform2");
    };
    assert_eq!(*out.direction().as_raw(), Point2::new(1.0e200, 1.0));
}

#[test]
fn a_placed_conic_is_not_a_stated_line() {
    let line = SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).expect("line"),
    );
    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("circle"),
    );
    let place = |basis: SolvedCurveGeometry| {
        SolvedCurveGeometry::Transformed(
            PlacedCurve::try_new(
                Box::new(basis),
                Transform::affine([
                    [1.0, 0.0, 0.0, 1.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .expect("placement"),
            )
            .expect("placed"),
        )
    };
    assert_eq!(line.stated_line(), Some(true));
    assert_eq!(place(line).stated_line(), Some(true));
    assert_eq!(circle.stated_line(), Some(false));
    assert_eq!(place(circle).stated_line(), Some(false));
    assert_eq!(
        SolvedCurveGeometry::Unknown { record: None }.stated_line(),
        None
    );
}
