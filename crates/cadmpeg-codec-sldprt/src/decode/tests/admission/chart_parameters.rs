// SPDX-License-Identifier: Apache-2.0
//! Trimmed curves on intersection charts that state points without parameters.

use std::f64::consts::FRAC_PI_2;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::Curve;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::parasolid::{triangle_line, triangle_sheet, Triangle};

const EPS_VALUE: f64 = 1.0e-12;

fn on_circle(angle: f64) -> [f64; 3] {
    [angle.cos(), angle.sin(), 0.0]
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
