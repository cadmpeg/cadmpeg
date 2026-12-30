// SPDX-License-Identifier: Apache-2.0

use super::{
    ends_on_chart, through_vertices, without_vertices, CurveCarrier, IntersectionCarrier,
    IntersectionSupportData,
};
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

fn square_chart() -> NurbsCurve {
    match square().carrier.geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart)) => chart,
        other => panic!("a solved spline: {other:?}"),
    }
}

/// The curve bulges 0.5 mm out of the side of the square at parameter 4, and
/// two edges end there.
#[test]
fn a_chart_runs_through_the_vertices_of_the_edges_that_share_it() {
    let chart = square_chart();
    let vertices = [
        (4.0, Point3::new(4.0, -0.5, 0.0)),
        (13.0, Point3::new(10.2, 3.0, 0.0)),
        (4.0, Point3::new(4.0, -0.5, 0.0)),
        (7.0, Point3::new(7.0, -0.4, 0.0)),
    ];
    let passed = through_vertices(&chart, &vertices, 0.6).expect("three more nodes");
    assert_eq!(
        passed.knots().as_slice(),
        [0.0, 0.0, 4.0, 7.0, 10.0, 13.0, 20.0, 30.0, 40.0, 40.0]
    );
    let poles = passed.pole_rows().raw_points();
    assert_eq!(
        [poles[1], poles[2], poles[4]],
        [vertices[0].1, vertices[3].1, vertices[1].1]
    );
    // The writer takes the same nodes out again.
    let ends = [4.0, 7.0, 13.0, 20.0];
    let stored = without_vertices(&passed, &ends[..3], 0.6);
    assert_eq!(stored.first(), Some(&chart));
    // An edge from a vertex to a point of the chart itself, which stays.
    let one = through_vertices(&chart, &vertices[1..2], 0.6).expect("one more node");
    assert_eq!(
        without_vertices(&one, &ends[2..], 0.6),
        std::slice::from_ref(&chart)
    );
    assert!(without_vertices(&chart, &[20.0], 0.6).is_empty());
    // Three edges, of which one ends at a point of the stored chart.
    let bulged = through_vertices(&chart, &vertices[..1], 0.6).expect("one more node");
    let beside = [vertices[1], (24.0, Point3::new(6.0, 10.3, 0.0))];
    let passed = through_vertices(&bulged, &beside, 0.6).expect("two more nodes");
    assert!(without_vertices(&passed, &[4.0, 13.0, 24.0], 0.6).contains(&bulged));
}

#[test]
fn a_chart_keeps_its_chord_beside_a_vertex_that_disagrees() {
    let chart = square_chart();
    let refused = |vertices: &[(f64, Point3)]| through_vertices(&chart, vertices, 0.6).is_none();
    let on = Point3::new(4.0, -0.5, 0.0);
    // Another place on the chord than the parameter states.
    assert!(refused(&[(4.0, Point3::new(4.01, -0.5, 0.0))]));
    // Farther from the chord than the chart is from its curve.
    assert!(refused(&[(4.0, Point3::new(4.0, -0.7, 0.0))]));
    // Already on the chart, at one of its points, and past its end.
    assert!(refused(&[(4.0, Point3::new(4.0, 0.0, 0.0))]));
    assert!(refused(&[(10.0, Point3::new(10.0, -0.5, 0.0))]));
    assert!(refused(&[(41.0, Point3::new(0.5, -1.0, 0.0))]));
    // Two vertices with one parameter.
    assert!(refused(&[(4.0, on), (4.0, Point3::new(4.0, 0.5, 0.0))]));
    assert!(!refused(&[(4.0, on)]));
    assert!(!refused(&[(4.0, Point3::new(4.004, -0.5, 0.0))]));
}
