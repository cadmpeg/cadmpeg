// SPDX-License-Identifier: Apache-2.0

use super::super::chart_samples::ChartSamples;
use super::super::native_parameters::PointChart;
use super::super::{IntersectionCurve, SupportUvLane};
use super::{move_seam, ArcEnd};
use crate::xmt::NonNullXmt;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

const EPS_VALUE: f64 = 1.0e-12;

/// A square walked once from the middle of its bottom side, with parameters
/// 0 to 8, and a lane whose `u` rises by 10 around it.
fn square_chart() -> IntersectionCurve {
    let points = [
        [1.0, 0.0],
        [2.0, 0.0],
        [2.0, 2.0],
        [0.0, 2.0],
        [0.0, 0.0],
        [1.0, 0.0],
    ]
    .map(|[x, y]| Point3::new(x, y, 0.0));
    let parameters = [0.0, 1.0, 3.0, 5.0, 7.0, 8.0];
    let lane = SupportUvLane::new(
        parameters.iter().map(|t| [t * 1.25, 4.0]).collect(),
        parameters.len(),
    );
    IntersectionCurve {
        references: [None; 6],
        xmt: 2,
        primary_support: NonNullXmt::try_from(3_u32).expect("support"),
        secondary_support: None,
        pos: 0,
        samples: ChartSamples::from_test_values(points.to_vec(), parameters.to_vec())
            .expect("samples"),
        point_chart: None,
        fit_tolerance: None,
        support_uv: [lane, None],
        ext_support_uv: [None, None],
        terminator_extended: [false; 2],
        limit_absent: false,
        rows_after_chart: false,
    }
}

fn end(x: f64, y: f64) -> ArcEnd {
    ArcEnd {
        position: Point3::new(x, y, 0.0),
        allowance: 1.0e-5,
    }
}

#[test]
fn an_arc_through_the_seam_moves_the_seam_outside_it() {
    // From (0, 0) at parameter 7 to (2, 0) at parameter 1.
    let moved = move_seam(&square_chart(), &[[end(0.0, 0.0), end(2.0, 0.0)]])
        .expect("the arc runs through the seam");
    let parameters = moved.samples.parameters();
    assert_eq!(parameters, [5.0, 7.0, 8.0, 9.0, 11.0, 13.0]);
    let points = moved.samples.points();
    assert_eq!(points.first(), points.last());
    assert_eq!(points[0], Point3::new(0.0, 2.0, 0.0));
    let lane = moved.support_uv[0].as_ref().expect("lane");
    for (row, parameter) in lane.iter().zip(parameters) {
        assert!((row.get()[0] - parameter * 1.25).abs() <= EPS_VALUE);
        assert!((row.get()[1] - 4.0).abs() <= EPS_VALUE);
    }
}

/// The native parameters start from the stored first point, wherever the
/// decoded chart starts.
#[test]
fn a_chart_that_stores_points_alone_is_told_its_new_seam() {
    let mut chart = square_chart();
    let points = chart.samples.points().into_iter();
    let points = points.map(|point| FinitePoint3::new(point).expect("a finite point"));
    let stated = PointChart::new(points.collect(), 0.0, 1.0);
    chart.point_chart = Some(stated.clone());
    let moved = move_seam(&chart, &[[end(0.0, 0.0), end(2.0, 0.0)]])
        .expect("the arc runs through the seam");
    assert_eq!(moved.point_chart, Some(stated.read_from(3)));
}

#[test]
fn an_arc_inside_the_chart_keeps_the_seam() {
    let chart = square_chart();
    assert!(move_seam(&chart, &[[end(2.0, 0.0), end(0.0, 0.0)]]).is_none());
    // An end on the seam reads as the domain end that the other one gives it.
    assert!(move_seam(&chart, &[[end(0.0, 0.0), end(1.0, 0.0)]]).is_none());
    assert!(move_seam(&chart, &[[end(1.0, 0.0), end(0.0, 0.0)]]).is_none());
}

#[test]
fn arcs_that_cover_every_chart_point_keep_the_seam() {
    let arcs = [
        [end(0.0, 0.0), end(2.0, 2.0)],
        [end(2.0, 2.0), end(0.0, 0.0)],
    ];
    assert!(move_seam(&square_chart(), &arcs).is_none());
}
