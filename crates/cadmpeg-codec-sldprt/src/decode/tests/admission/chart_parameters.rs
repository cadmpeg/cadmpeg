// SPDX-License-Identifier: Apache-2.0
//! Trimmed curves on intersection charts that state points without parameters.

use std::f64::consts::FRAC_PI_2;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::parasolid::{triangle_line, triangle_sheet, Triangle};

const EPS_VALUE: f64 = 1.0e-12;

/// The angles of the chart points on the unit circle, in steps of unequal
/// length. The edge runs from angle 0 to a right angle, which no chart point
/// has.
const ANGLES: [f64; 7] = [-0.55, -0.45, 0.25, 0.4, 1.1, 1.25, 1.95];

fn on_circle(angle: f64) -> [f64; 3] {
    [angle.cos(), angle.sin(), 0.0]
}

/// The native parameters of the chart points under a unit base scale. A chord
/// over the angle `d` is `2 sin(d/2)` long and makes the angle `d/2` with the
/// tangents at both its ends, so its scale is `cos(d_0/2) / cos(d/2)`.
fn native_parameters() -> Vec<f64> {
    let first = ((ANGLES[1] - ANGLES[0]) / 2.0).cos();
    let mut parameters = vec![0.0];
    for pair in ANGLES.windows(2) {
        let last = parameters[parameters.len() - 1];
        parameters.push(last + 2.0 * ((pair[1] - pair[0]) / 2.0).tan() * first);
    }
    parameters
}

/// The native parameter at `angle`: the chart runs along each chord in
/// proportion to the foot of the curve point on it.
fn native_parameter(angle: f64) -> f64 {
    let parameters = native_parameters();
    let at = ANGLES.iter().rposition(|start| *start <= angle).unwrap();
    let [low, high] = [ANGLES[at], ANGLES[at + 1]];
    let share = 0.5 + (angle - f64::midpoint(low, high)).sin() / (2.0 * ((high - low) / 2.0).sin());
    parameters[at] + share * (parameters[at + 1] - parameters[at])
}

/// The triangle whose edge from `(1, 0, 0)` to `(0, 1, 0)` m is on a
/// `TRIMMED_CURVE` of the intersection of plane 100 and the surface 200 that
/// `surface` states. The chart holds the points of the unit circle at
/// `angles`, and the trimmed curve states `parameters` for the edge vertices.
fn decode_arc_edge(
    angles: &[f64; 7],
    parameters: [f64; 2],
    surface: impl FnOnce(&mut XtNodes),
) -> EditableDecodeResult {
    let origin = [0.0; 3];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin).with_curves([70, 71, 191])]);
    triangle_line(&mut nodes, 10, origin, 0);
    triangle_line(&mut nodes, 10, origin, 1);
    surface(&mut nodes);
    nodes
        .intersection(190, [100, 200], 194, (195, 196))
        .chart(194, (0.0, 1.0), 0.07, &angles.map(on_circle))
        .limit(195, b'L', on_circle(angles[0]))
        .limit(196, b'L', on_circle(angles[6]))
        .trimmed_curve(191, 190, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], parameters);
    let source = crate::test_support::container::sldprt_with_body(&nodes.stream_body());
    EditableDecodeResult::from(
        crate::SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    )
}

/// The native parameters of the edge vertices on the chart of [`ANGLES`].
fn native_ends() -> [f64; 2] {
    [0.0, FRAC_PI_2].map(native_parameter)
}

/// The curve of edge 42 and its range.
fn arc_carrier(decoded: &EditableDecodeResult) -> (&Curve, [f64; 2]) {
    let model = &decoded.ir().geometry;
    let edge = model
        .edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with("edge#42"))
        .expect("edge 42");
    let curve = model
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.curve())
        .expect("a curve on edge 42");
    let range = edge.param_range().expect("a range on edge 42");
    (curve, range.get())
}

fn chart_lanes(curve: &Curve) -> (Vec<f64>, Vec<Point3>) {
    let Some(SolvedCurveGeometry::Nurbs(chart)) = curve.geometry.solved() else {
        panic!("a degree-1 chart: {:?}", curve.geometry)
    };
    let knots = chart.knots().as_slice();
    (
        knots[1..knots.len() - 1].to_vec(),
        chart.pole_rows().raw_points(),
    )
}

fn assumes_chord_parameters(decoded: &EditableDecodeResult) -> bool {
    decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::GeometryCarrierAssumed.kind()
            && loss
                .message
                .contains("accumulated chords in place of the native parameters")
    })
}

/// A cylinder that crosses plane 100 along the unit circle.
fn crossing_cylinder(nodes: &mut XtNodes) {
    nodes.cylinder(200, [0.0; 3], [0.0, 0.0, 1.0], 1.0, [1.0, 0.0, 0.0]);
}

/// A torus that touches plane 100 along the unit circle, where neither states
/// which way the circle runs.
fn touching_torus(nodes: &mut XtNodes) {
    nodes.torus(
        200,
        [0.0, 0.0, 0.25],
        [0.0, 0.0, 1.0],
        1.0,
        0.25,
        [1.0, 0.0, 0.0],
    );
}

/// Whether edge 42 runs on the chart of [`ANGLES`] by its native parameters.
fn assert_native_arc(decoded: &EditableDecodeResult) {
    let (curve, range) = arc_carrier(decoded);
    // The refined chart keeps the parameters of the chart points as knots.
    let (knots, _) = chart_lanes(curve);
    let expected = native_parameters();
    assert!((knots[knots.len() - 1] - expected[6]).abs() <= EPS_VALUE);
    for expected in expected {
        assert!(
            knots
                .iter()
                .any(|knot| (knot - expected).abs() <= EPS_VALUE),
            "{expected} in {knots:?}"
        );
    }
    // Each end moves to the place of the refined chart nearest to its vertex.
    for (end, native) in range.iter().zip(native_ends()) {
        let miss = (end - native).abs();
        assert!(miss <= 5.0e-3, "{miss}");
    }
    assert!(!assumes_chord_parameters(decoded));
}

#[test]
fn a_trim_past_the_chart_ends_by_rounding_is_the_whole_chart() {
    // Equal chords, so the accumulated chords are the native parameters.
    let angles = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0].map(|step| step * FRAC_PI_2 / 6.0);
    let length = 12.0 * (FRAC_PI_2 / 12.0).sin();
    // The chart on the torus has no refinement, which would find the ends anew.
    for surface in [crossing_cylinder, touching_torus] {
        let losses = |decoded: &EditableDecodeResult| {
            let losses = &decoded.report().losses;
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>()
        };
        let exact = losses(&decode_arc_edge(&angles, [0.0, length], surface));
        for past in [1.0e-12, 1.0e-9] {
            let decoded = decode_arc_edge(&angles, [-past, length + past], surface);
            assert_eq!(losses(&decoded), exact);
            let (curve, range) = arc_carrier(&decoded);
            // The edge keeps the intersection, not a bounded copy of its chart.
            assert!(curve.geometry.procedural_construction().is_some());
            assert_eq!(range[0], 0.0);
            assert!((range[1] - length).abs() <= EPS_VALUE);
        }
    }
}

#[test]
fn a_trim_on_crossing_supports_binds_by_the_native_chart_parameters() {
    assert_native_arc(&decode_arc_edge(&ANGLES, native_ends(), crossing_cylinder));
}

#[test]
fn a_trim_where_a_blend_touches_its_support_binds_by_the_native_chart_parameters() {
    // The ball rolls on plane 100 round the outside of a cylinder. It touches
    // the plane along the unit circle, below its centre. A swept surface
    // resolves only after the blend that names it.
    let cylinder: fn(&mut XtNodes) = |nodes| {
        nodes.cylinder(201, [0.0; 3], [0.0, 0.0, 1.0], 0.75, [1.0, 0.0, 0.0]);
    };
    let swept: fn(&mut XtNodes) = |nodes| {
        nodes
            .circle(203, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.75)
            .swept_surface(201, 203, [0.0, 0.0, 1.0]);
    };
    for round in [cylinder, swept] {
        assert_native_arc(&decode_arc_edge(&ANGLES, native_ends(), |nodes| {
            round(nodes);
            nodes
                .circle(202, [0.0, 0.0, 0.25], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
                .blend_surface(200, [100, 201], 202, 0.25);
        }));
    }
}

#[test]
fn a_chart_on_touching_supports_keeps_its_chords_and_reports_them() {
    let decoded = decode_arc_edge(&ANGLES, native_ends(), touching_torus);
    let (curve, _) = arc_carrier(&decoded);
    let (parameters, _) = chart_lanes(curve);
    let chords: f64 = ANGLES
        .windows(2)
        .map(|pair| 2.0 * ((pair[1] - pair[0]) / 2.0).sin())
        .sum();
    assert!((parameters[parameters.len() - 1] - chords).abs() <= EPS_VALUE);
    assert!(assumes_chord_parameters(&decoded));
}

/// The chart on the torus stays as it is stored, so its chords cut off the
/// arc. The vertices of the edge lie beside two of them.
#[test]
fn a_stored_chart_runs_through_the_vertices_of_its_edges() {
    let mut parameters = vec![0.0];
    for pair in ANGLES.windows(2) {
        let chord = 2.0 * ((pair[1] - pair[0]) / 2.0).sin();
        parameters.push(parameters[parameters.len() - 1] + chord);
    }
    let foot = |angle: f64| {
        let at = ANGLES.iter().rposition(|start| *start <= angle).unwrap();
        let [low, high] = [ANGLES[at], ANGLES[at + 1]];
        let middle = angle - f64::midpoint(low, high);
        parameters[at] + ((high - low) / 2.0).sin() + middle.sin()
    };
    let ends = [0.0, FRAC_PI_2].map(foot);
    let decoded = decode_arc_edge(&ANGLES, ends, touching_torus);
    let (curve, range) = arc_carrier(&decoded);
    assert!(curve.geometry.procedural_construction().is_some());
    let (knots, points) = chart_lanes(curve);
    assert_eq!(points.len(), ANGLES.len() + 2);
    let vertices = [[1000.0, 0.0], [0.0, 1000.0]].map(|[x, y]| Point3::new(x, y, 0.0));
    for ((end, stated), vertex) in range.into_iter().zip(ends).zip(vertices) {
        assert!((end - stated).abs() <= EPS_VALUE);
        let node = knots.iter().position(|knot| *knot == end);
        let node = node.expect("a node at the end of the edge");
        assert!(points[node].distance(vertex) <= 1.0e-9);
    }
}
