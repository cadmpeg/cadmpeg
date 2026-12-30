// SPDX-License-Identifier: Apache-2.0

use super::super::chart_samples::ChartSamples;
use super::super::native_parameters::PointChart;
use super::super::{IntersectionCurve, SupportUvLane};
use super::{move_seam, move_seam_to_trims, ArcEnd, TrimLimit};
use crate::xmt::NonNullXmt;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

const EPS_VALUE: f64 = 1.0e-12;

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
        base_scale_assumed: false,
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

fn limit(x: f64, y: f64, parameter: f64) -> TrimLimit {
    TrimLimit {
        end: end(x, y),
        parameter,
    }
}

/// The trimmed curves run from (2, 2) to (0, 2) and, past the end of the chart,
/// from (0, 0) to (1.5, 0). A start between them holds both.
#[test]
fn a_trim_past_the_end_of_the_chart_moves_the_seam_before_every_trim() {
    let chart = square_chart();
    let moved = move_seam_to_trims(
        &chart,
        &[
            limit(0.0, 0.0, 7.0),
            limit(1.5, 0.0, 8.5),
            limit(2.0, 2.0, 3.0),
            limit(0.0, 2.0, 5.0),
        ],
        &[[end(2.0, 0.0), end(2.0, 1.0)]],
    )
    .expect("a start before every trim");
    assert_eq!(moved.samples.parameters()[0], 1.0);
    assert_eq!(moved.samples.points()[0], Point3::new(2.0, 0.0, 0.0));
}

#[test]
fn trims_that_no_start_holds_keep_the_seam() {
    let chart = square_chart();
    // Every parameter is in the interval of the chart.
    let inside = [limit(2.0, 0.0, 1.0), limit(1.0, 0.0, 8.0)];
    assert!(move_seam_to_trims(&chart, &inside, &[]).is_none());
    // The first trim lies before each start that holds the second.
    let apart = [
        limit(1.5, 0.0, 0.5),
        limit(2.0, 0.0, 1.0),
        limit(0.0, 0.0, 7.0),
        limit(2.0, 0.0, 9.0),
    ];
    assert!(move_seam_to_trims(&chart, &apart, &[]).is_none());
    // An edge without a trim runs once round from the start of the chart.
    let past = [limit(0.0, 0.0, 7.0), limit(1.5, 0.0, 8.5)];
    assert!(move_seam_to_trims(&chart, &past, &[]).is_some());
    let ring = [[end(1.0, 0.0), end(1.0, 0.0)]];
    assert!(move_seam_to_trims(&chart, &past, &ring).is_none());
}
