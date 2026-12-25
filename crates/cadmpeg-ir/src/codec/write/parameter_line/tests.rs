// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, PI};

use super::ParameterLine;
use crate::eval::admission::EvaluationAdmission;
use crate::geometry::analytic::{CircleCurve, CylinderSurface};
use crate::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::index::ModelIndex;
use crate::math::{Point2, Point3, Vector3};
use crate::topology::Sense;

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

/// The circle at the height 3 of a cylinder of radius 2, from the quarter to
/// the half turn.
fn quarter() -> ParameterLine {
    ParameterLine::new(
        [FRAC_PI_2, PI],
        FRAC_PI_2,
        Point2::new(FRAC_PI_2, 3.0),
        Point2::new(1.0, 0.0),
    )
}

#[test]
fn a_coedge_against_its_edge_starts_at_the_last_place() {
    let mut line = quarter();
    line.shift([1.0, -1.0]);
    let (first, last) = (
        Point2::new(FRAC_PI_2 + 1.0, 2.0),
        Point2::new(PI + 1.0, 2.0),
    );
    assert_eq!(line.ends(Sense::Forward), [first, last]);
    assert_eq!(line.ends(Sense::Reversed), [last, first]);
}

#[test]
fn a_line_follows_the_edge_that_its_image_covers() {
    let ir = crate::CadIr::empty();
    let index = ModelIndex::new_model_only(&ir);
    let cylinder = CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), Z, X, 2.0).unwrap();
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder));
    let circle = CircleCurve::try_new(Point3::new(0.0, 0.0, 3.0), Z, X, 2.0).unwrap();
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle));
    let follows = |line: ParameterLine| {
        line.follows(
            EvaluationAdmission::Standard,
            &index,
            &surface,
            &curve,
            1e-9,
        )
        .unwrap()
    };
    assert!(follows(quarter()));
    let mut lifted = quarter();
    lifted.shift([0.0, 1e-6]);
    assert!(!follows(lifted));
}
