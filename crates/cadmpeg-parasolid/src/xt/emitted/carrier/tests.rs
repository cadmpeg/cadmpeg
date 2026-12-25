// SPDX-License-Identifier: Apache-2.0

use super::{ends_on_chart, CurveCarrier, IntersectionCarrier, IntersectionSupportData};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;

/// A chart along the sides of a 10 mm square with parameters `0..=40`.
fn square() -> IntersectionCarrier {
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(10.0, 10.0, 0.0),
        Point3::new(0.0, 10.0, 0.0),
        Point3::new(0.0, 0.0, 0.0),
    ];
    let knots = vec![0.0, 0.0, 10.0, 20.0, 30.0, 40.0, 40.0];
    let curve =
        NurbsCurve::from_lanes(1, knots, corners.to_vec(), None, false).expect("a polyline");
    IntersectionCarrier {
        carrier: CurveCarrier {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            parameter_range: None,
        },
        support_data: IntersectionSupportData {
            supports: [0, 0],
            fit_tolerance_mm: Some(1.0e-3),
        },
    }
}

fn lanes(carrier: &IntersectionCarrier) -> (Vec<f64>, Vec<Point3>, [f64; 2]) {
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) = &carrier.carrier.geometry else {
        panic!("a solved spline");
    };
    let NurbsPoles3::Polynomial { points } = curve.pole_rows() else {
        panic!("a polynomial spline");
    };
    (
        curve.knots().as_slice().to_vec(),
        points.iter().map(|pole| pole.get()).collect(),
        carrier.carrier.parameter_range.expect("a range").get(),
    )
}

/// The chart runs 1 mm for each unit of its parameter, so the linear
/// resolution is 1e-5 wide.
#[test]
fn a_parameter_past_the_chart_by_less_than_the_linear_resolution_is_its_end() {
    let carrier = square();
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart)) = &carrier.carrier.geometry else {
        panic!("a solved spline");
    };
    let on_chart = |parameters| ends_on_chart(chart, parameters);
    assert!(on_chart([3.0, 7.0]));
    assert!(on_chart([-9.0e-6, 7.0]));
    assert!(on_chart([40.0 + 9.0e-6, 7.0]));
    assert!(!on_chart([-1.1e-5, 7.0]));
    assert!(!on_chart([3.0, 40.0 + 1.1e-5]));
    // Both ends on one end of the chart bound no curve.
    assert!(!on_chart([40.0, 40.0 + 1.0e-6]));
}

/// Parameters past the end of a closed chart go on round it, also where the
/// end of the chart is within the chordal error of the stored points.
#[test]
fn parameters_past_a_closed_chart_go_on_round_it() {
    let mut chart = square();
    chart.support_data.fit_tolerance_mm = Some(4.0);
    let points = [Point3::new(0.0, 3.0, 0.0), Point3::new(3.0, 0.0, 0.0)];
    let (knots, poles, range) = lanes(&chart.bounded(points, [37.0, 43.0]).expect("bound"));
    assert_eq!(range, [37.0, 43.0]);
    assert_eq!(knots, [37.0, 37.0, 40.0, 43.0, 43.0]);
    assert_eq!(poles, [points[0], Point3::new(0.0, 0.0, 0.0), points[1]]);
}

/// The width of a ring that starts between two chart points rounds to more
/// than the period.
#[test]
fn a_ring_past_the_seam_takes_one_rounded_turn() {
    let chart = square();
    let point = Point3::new(5.0, 0.0, 0.0);
    let to = 45.0 + 1.0e-9;
    let (_, poles, range) = lanes(&chart.bounded([point, point], [5.0, to]).expect("bound"));
    assert_eq!(range, [5.0, to]);
    assert_eq!(poles.len(), 6);
    assert!(chart.bounded([point, point], [5.0, 45.1]).is_none());
}
