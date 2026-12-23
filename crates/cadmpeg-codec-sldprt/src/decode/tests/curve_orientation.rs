// SPDX-License-Identifier: Apache-2.0
//! Edge direction against the curve sense and the vertex parameters.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::topology::Sense;

use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::{triangle_line, triangle_sheet, Triangle};
use crate::SldprtCodec;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

/// The triangle whose EDGE 41, stored from VERTEX 50 at (0, 0, 0) to VERTEX
/// 51 at (1, 0, 0), is on the curve 71 that `curve` adds.
fn decode_curve_edge(
    curve: impl FnOnce(&mut XtNodes),
) -> (String, String, Sense, Option<[f64; 2]>) {
    let triangle = Triangle::at(10, [0.0, 0.0, 0.0]).with_curves([70, 71, 72]);
    let mut nodes = triangle_sheet(&[triangle]);
    triangle_line(&mut nodes, 10, [0.0, 0.0, 0.0], 0);
    triangle_line(&mut nodes, 10, [0.0, 0.0, 0.0], 2);
    curve(&mut nodes);
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let geometry = &decoded.ir().geometry;
    let edge = geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with("#41"))
        .unwrap_or_else(|| panic!("edge 41 in {:?}", geometry.edges));
    let coedge = geometry
        .coedges
        .iter()
        .find(|coedge| coedge.edge == edge.id)
        .unwrap();
    (
        edge.ends.as_ref().unwrap().start.as_str().to_owned(),
        edge.ends.as_ref().unwrap().end.as_str().to_owned(),
        coedge.sense,
        edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
    )
}

fn decode_line_edge(forward: bool) -> (String, String, Sense) {
    let (start, end, sense, _) = decode_curve_edge(|nodes| {
        nodes
            .line(71, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
            .sense(forward);
    });
    (start, end, sense)
}

/// A circle about +z whose short arc from (1, 0, 0) to (0, 0, 0) in the
/// direction of increasing parameter spans `SHORT_ARC_DEGREES`.
const SHORT_ARC_DEGREES: f64 = 1.5;

fn short_arc_radius() -> f64 {
    0.5 / (SHORT_ARC_DEGREES.to_radians() / 2.0).sin()
}

fn short_arc_center() -> [f64; 3] {
    let radius = short_arc_radius();
    [0.5, -(radius * radius - 0.25).sqrt(), 0.0]
}

/// The sweep in degrees from the neutral start vertex to the neutral end
/// vertex in the direction of increasing circle parameter.
fn circle_sweep_degrees(start: &str, end: &str) -> f64 {
    let center = short_arc_center();
    let vertex = |name: &str| match name {
        name if name.ends_with("#50") => [0.0, 0.0],
        name if name.ends_with("#51") => [1.0, 0.0],
        name => panic!("unexpected vertex {name}"),
    };
    let angle = |point: [f64; 2]| (point[1] - center[1]).atan2(point[0] - center[0]);
    (angle(vertex(end)) - angle(vertex(start)))
        .rem_euclid(std::f64::consts::TAU)
        .to_degrees()
}

fn decode_circle_edge(forward: bool) -> (String, String, Sense) {
    let (start, end, sense, _) = decode_curve_edge(|nodes| {
        nodes
            .circle(
                71,
                short_arc_center(),
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                short_arc_radius(),
            )
            .sense(forward);
    });
    (start, end, sense)
}

#[test]
fn against_marker_trims_a_circle_edge_through_its_short_arc() {
    let (start, end, sense) = decode_circle_edge(false);
    assert_eq!(sense, Sense::Reversed);
    let sweep = circle_sweep_degrees(&start, &end);
    assert!((sweep - SHORT_ARC_DEGREES).abs() < 1.0e-9, "{sweep}");
}

#[test]
fn along_marker_trims_a_circle_edge_through_its_long_arc() {
    let (start, end, sense) = decode_circle_edge(true);
    assert_eq!(sense, Sense::Forward);
    let sweep = circle_sweep_degrees(&start, &end);
    assert!(
        (sweep - (360.0 - SHORT_ARC_DEGREES)).abs() < 1.0e-9,
        "{sweep}"
    );
}

#[test]
fn along_marker_keeps_the_stored_edge_direction() {
    let (start, end, sense) = decode_line_edge(true);
    assert!(start.ends_with("#50"), "{start}");
    assert!(end.ends_with("#51"), "{end}");
    assert_eq!(sense, Sense::Forward);
}

#[test]
fn against_marker_reverses_the_stored_edge_direction() {
    let (start, end, sense) = decode_line_edge(false);
    assert!(start.ends_with("#51"), "{start}");
    assert!(end.ends_with("#50"), "{end}");
    assert_eq!(sense, Sense::Reversed);
}

/// The triangle's EDGE 41, stored from (0, 0, 0) to (1, 0, 0), on a
/// degree-one B-spline from `first` to `last` over the knot domain `[0, 1]`.
/// The ascending vertex parameters are the derived EDGE range.
fn decode_spline_edge(
    first: [f64; 3],
    last: [f64; 3],
) -> (String, String, Sense, Option<[f64; 2]>) {
    decode_curve_edge(|nodes| {
        nodes.nurbs_curve(71, 80, 1, &[first, last], &[0.0, 1.0], &[2, 2]);
    })
}

fn assert_range(range: Option<[f64; 2]>, expected: [f64; 2]) {
    let range = range.expect("derived range");
    assert!(
        (range[0] - expected[0]).abs() < 1.0e-9 && (range[1] - expected[1]).abs() < 1.0e-9,
        "{range:?}"
    );
}

#[test]
fn spline_edge_along_its_curve_keeps_the_stored_direction() {
    let (start, end, sense, range) = decode_spline_edge([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    assert!(start.ends_with("#50"), "{start}");
    assert!(end.ends_with("#51"), "{end}");
    assert_eq!(sense, Sense::Forward);
    assert_range(range, [0.0, 1.0]);
}

#[test]
fn spline_edge_against_its_curve_reverses_the_stored_direction() {
    let (start, end, sense, range) = decode_spline_edge([1.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
    assert!(start.ends_with("#51"), "{start}");
    assert!(end.ends_with("#50"), "{end}");
    assert_eq!(sense, Sense::Reversed);
    assert_range(range, [0.0, 1.0]);
}

#[test]
fn a_spline_edge_inside_its_curve_takes_its_direction_from_its_vertex_parameters() {
    // The curve runs past both vertices and against the stored direction.
    let (start, end, sense, range) = decode_spline_edge([2.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
    assert!(start.ends_with("#51"), "{start}");
    assert!(end.ends_with("#50"), "{end}");
    assert_eq!(sense, Sense::Reversed);
    assert_range(range, [1.0 / 3.0, 2.0 / 3.0]);
    // The same curve runs with the stored direction.
    let (start, end, sense, range) = decode_spline_edge([-1.0, 0.0, 0.0], [2.0, 0.0, 0.0]);
    assert!(start.ends_with("#50"), "{start}");
    assert!(end.ends_with("#51"), "{end}");
    assert_eq!(sense, Sense::Forward);
    assert_range(range, [1.0 / 3.0, 2.0 / 3.0]);
}

#[test]
fn native_brep_nurbs_subset_evaluation_emits_one_nurbs_curve() {
    let triangle = Triangle::at(10, [0.0, 0.0, 0.0]).with_curves([70, 90, 72]);
    let mut nodes = triangle_sheet(&[triangle]);
    triangle_line(&mut nodes, 10, [0.0, 0.0, 0.0], 0);
    triangle_line(&mut nodes, 10, [0.0, 0.0, 0.0], 2);
    nodes
        .nurbs_curve(
            71,
            80,
            1,
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[2, 2],
        )
        .trimmed_curve(90, 71, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], [0.0, 1.0]);
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(
        decoded
            .ir()
            .geometry
            .curves
            .iter()
            .filter(|curve| matches!(
                &curve.geometry,
                cadmpeg_ir::geometry::CurveGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(_)
                )
            ))
            .count(),
        1
    );
}

#[test]
fn full_circle_edge_composes_trimmed_curve_and_basis_senses() {
    for (trim_forward, circle_forward, expected) in [
        (true, false, Sense::Reversed),
        (false, false, Sense::Forward),
        (true, true, Sense::Forward),
        (false, true, Sense::Reversed),
    ] {
        let mut nodes = XtNodes::new();
        nodes
            .body(900, 3, 901, 902)
            .region(902, 900, 901, (1, 1), b'S')
            .shell(901, 900, 902, 10)
            .face(10, 901, 20, 100, true, (1, 1), 1)
            .loop_(20, 30, 10, 1)
            .fin(30, 20, 30, 30, 1, 31, 40, true)
            .fin(31, 1, 1, 1, 1, 30, 40, false)
            .edge(40, 30, 210)
            .plane(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .circle(200, [1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.5)
            .sense(circle_forward)
            .trimmed_curve(
                210,
                200,
                [[1.5, 2.0, 0.0], [1.5, 2.0, 0.0]],
                [0.0, std::f64::consts::TAU],
            )
            .sense(trim_forward);
        let decoded = SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
                &DecodeOptions::default(),
            )
            .unwrap();
        let geometry = &decoded.ir().geometry;
        let edge = geometry
            .edges
            .iter()
            .find(|edge| edge.id.as_str().ends_with("#40"))
            .unwrap();
        let ends = edge.ends.as_ref().unwrap();
        assert_eq!(ends.start, ends.end);
        let coedge = geometry
            .coedges
            .iter()
            .find(|coedge| coedge.edge == edge.id)
            .unwrap();
        assert_eq!(
            coedge.sense, expected,
            "trim_forward={trim_forward}, circle_forward={circle_forward}"
        );
    }
}
