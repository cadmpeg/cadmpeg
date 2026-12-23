// SPDX-License-Identifier: Apache-2.0
//! The writer's span for an edge that stores no parameter range.

use super::super::edge_span;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::{EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::{push_vertex, radius_ten_circle, square_loop, square_path};
use cadmpeg_test_support::solids::closed_edge;
use std::f64::consts::TAU;

const MISSING_RANGE: &str = "IGES semantic writer requires a parameter range for edge";

/// A document with one vertex per position, keyed `v0`, `v1`, ...
fn vertices_at(positions: &[Point3]) -> CadIr {
    let mut ir = CadIr::empty();
    for (index, position) in positions.iter().enumerate() {
        push_vertex(&mut ir, &format!("v{index}"), *position);
    }
    ir
}

fn refusal(ir: &CadIr, edge: &Edge, geometry: &CurveGeometry) -> String {
    test_ctx!(ctx);
    match edge_span(&ctx, ir, edge, geometry) {
        Err(CodecError::NotImplemented(message)) => message,
        _ => panic!("expected a not-implemented refusal"),
    }
}

#[test]
fn closed_circle_edge_without_range_spans_one_revolution() {
    test_ctx!(ctx);
    let ir = vertices_at(&[Point3::new(10.0, 0.0, 0.0)]);
    let edge = closed_edge("circle", "circle", "v0");
    let span =
        edge_span(&ctx, &ir, &edge, &radius_ten_circle()).expect("a closed circle edge has a span");
    assert_eq!(span.range.get(), [0.0, TAU]);
    assert_eq!(span.start, Point3::new(10.0, 0.0, 0.0));
    assert_eq!(span.end, span.start);
}

#[test]
fn closed_ellipse_edge_without_range_spans_one_revolution() {
    test_ctx!(ctx);
    let ir = vertices_at(&[Point3::new(0.0, 0.0, 6.0)]);
    let edge = closed_edge("ellipse", "ellipse", "v0");
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            6.0,
            2.0,
        )
        .expect("ellipse"),
    ));
    let span = edge_span(&ctx, &ir, &edge, &geometry).expect("a closed ellipse edge has a span");
    assert_eq!(span.range.get(), [0.0, TAU]);
}

#[test]
fn closed_periodic_nurbs_edge_without_range_spans_its_knot_domain() {
    test_ctx!(ctx);
    let ir = vertices_at(&[Point3::new(0.0, 0.0, 0.0)]);
    let edge = closed_edge("loop", "loop", "v0");
    let span = edge_span(&ctx, &ir, &edge, &square_loop(true)).expect("a periodic loop has a span");
    assert_eq!(span.range.get(), [0.0, 4.0]);
}

#[test]
fn closed_clamped_nurbs_edge_without_range_spans_its_knot_domain() {
    test_ctx!(ctx);
    let ir = vertices_at(&[Point3::new(0.0, 0.0, 0.0)]);
    let edge = closed_edge("loop", "loop", "v0");
    let span = edge_span(&ctx, &ir, &edge, &square_loop(false)).expect("a clamped loop has a span");
    assert_eq!(span.range.get(), [0.0, 4.0]);
}

#[test]
fn closed_edge_on_an_open_clamped_nurbs_without_range_is_refused() {
    let ir = vertices_at(&[Point3::new(0.0, 0.0, 0.0)]);
    let edge = closed_edge("path", "path", "v0");
    let geometry = square_path(false, Point3::new(0.0, 0.5, 0.0));
    assert!(refusal(&ir, &edge, &geometry).starts_with(MISSING_RANGE));
}

#[test]
fn closed_nurbs_edge_off_the_domain_start_is_refused() {
    let ir = vertices_at(&[Point3::new(1.0, 1.0, 0.0)]);
    let edge = closed_edge("loop", "loop", "v0");
    assert!(refusal(&ir, &edge, &square_loop(false)).starts_with(MISSING_RANGE));
}

#[test]
fn closed_edge_on_a_line_without_range_is_refused() {
    let ir = vertices_at(&[Point3::new(0.0, 0.0, 0.0)]);
    let edge = closed_edge("line", "line", "v0");
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).expect("line"),
    ));
    assert!(refusal(&ir, &edge, &geometry).starts_with(MISSING_RANGE));
}

#[test]
fn open_circle_edge_without_range_is_refused() {
    let ir = vertices_at(&[Point3::new(10.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)]);
    let mut edge = closed_edge("arc", "circle", "v0");
    edge.ends.as_mut().expect("edge has vertices").end =
        VertexId::mint("test:model:vertex#v1").expect("identity grammar");
    assert!(refusal(&ir, &edge, &radius_ten_circle()).starts_with(MISSING_RANGE));
}

#[test]
fn closed_circle_edge_off_the_period_origin_is_refused() {
    let ir = vertices_at(&[Point3::new(0.0, 10.0, 0.0)]);
    let edge = closed_edge("circle", "circle", "v0");
    assert!(refusal(&ir, &edge, &radius_ten_circle()).starts_with(MISSING_RANGE));
}
