// SPDX-License-Identifier: Apache-2.0
use super::BoundedCurve;
use crate::geometry::InlineCurve;
use crate::math::{Point3, Vector3};
use crate::topology::IncreasingParameterInterval;
use crate::units::FinitePoint3;

fn point(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, y, z)).expect("finite point")
}

#[test]
fn a_segment_measures_its_length_from_its_start() {
    let segment =
        BoundedCurve::segment(point(1.0, 2.0, 3.0), point(1.0, 5.0, 7.0)).expect("segment");
    let InlineCurve::Line(line) = &segment.carrier else {
        panic!("a segment is a line");
    };
    assert_eq!(line.origin(), point(1.0, 2.0, 3.0));
    assert_eq!(*line.direction().as_raw(), Vector3::new(0.0, 0.6, 0.8));
    assert_eq!(
        segment.range.map(IncreasingParameterInterval::endpoints),
        Some([0.0, 5.0])
    );
}

#[test]
fn two_equal_points_have_no_segment() {
    assert_eq!(
        BoundedCurve::segment(point(1.0, 2.0, 3.0), point(1.0, 2.0, 3.0)),
        None
    );
}
