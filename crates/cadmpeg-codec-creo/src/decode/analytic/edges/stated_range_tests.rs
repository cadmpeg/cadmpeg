// SPDX-License-Identifier: Apache-2.0

use super::{stated_edge_range, StatedEdgeRange};
use cadmpeg_ir::eval::{admission::EvaluationAdmission, decode::curve_point};
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;

const ACCURACY: f64 = 0.25;
const EPS_TEST: f64 = 1.0e-12;
const EPS_PLACE: f64 = 1.0e-9;

fn line() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(-1.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid line"),
    ))
}

fn spline() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(2.0, 2.0, 0.0),
                Point3::new(4.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid spline"),
    ))
}

fn range(geometry: &mut CurveGeometry, points: [[f64; 3]; 2]) -> Option<StatedEdgeRange> {
    crate::decode::with_service_context(|ctx| {
        stated_edge_range(
            ctx,
            geometry,
            points,
            PositiveReal::new(ACCURACY).expect("positive accuracy"),
        )
    })
    .expect("range evaluation")
}

#[track_caller]
fn assert_ends_meet(mut geometry: CurveGeometry, points: [[f64; 3]; 2], gaps: [f64; 2]) {
    let stated = range(&mut geometry, points).expect("range within the stated accuracy");
    assert!(stated.range[0] < stated.range[1]);
    for end in 0..2 {
        assert!((stated.end_gaps[end] - gaps[end]).abs() <= EPS_TEST);
        let at = curve_point(EvaluationAdmission::Standard, &geometry, stated.range[end])
            .expect("curve end");
        assert!((at.distance(Point3::from(points[end])) - gaps[end]).abs() <= EPS_TEST);
    }
}

#[test]
fn a_line_and_an_open_spline_run_with_the_edge() {
    let near = [0.0, 0.0, 0.125];
    let far = [4.0, 0.0, 0.0625];
    for geometry in [line(), spline()] {
        assert_ends_meet(geometry.clone(), [near, far], [0.125, 0.0625]);
        assert_ends_meet(geometry, [far, near], [0.0625, 0.125]);
    }
}

#[test]
fn an_endpoint_outside_the_accuracy_states_no_range() {
    let near = [0.0, 0.0, 0.0];
    for mut geometry in [line(), spline()] {
        assert!(range(&mut geometry, [near, [4.0, 0.0, 0.2501]]).is_none());
        assert!(range(&mut geometry, [[0.0, 0.0, 0.2501], [4.0, 0.0, 0.0]]).is_none());
        assert!(range(&mut geometry, [near, [0.125, 0.0, 0.0]]).is_none());
    }
}

#[test]
fn a_spline_that_runs_past_an_endpoint_is_trimmed_there() {
    const PLACE: f64 = 0.96875;
    let start = [0.0; 3];
    let end = curve_point(EvaluationAdmission::Standard, &spline(), PLACE).expect("place");
    let end = [end.x, end.y, end.z];
    assert!(Point3::from(end).distance(Point3::new(4.0, 0.0, 0.0)) < ACCURACY);
    let mut forward = spline();
    let stated = range(&mut forward, [start, end]).expect("trimmed range");
    assert!((stated.range[1] - PLACE).abs() <= EPS_PLACE);
    assert!(stated.end_gaps[1] <= EPS_PLACE);
    let mut backward = spline();
    let stated = range(&mut backward, [end, start]).expect("trimmed reversed range");
    assert!((stated.range[0] - (1.0 - PLACE)).abs() <= EPS_PLACE);
    assert!(stated.end_gaps[0] <= EPS_PLACE);
}
