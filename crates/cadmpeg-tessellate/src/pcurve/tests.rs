// SPDX-License-Identifier: Apache-2.0

use super::{bezier, controls, spline, Node};

fn node(t: f64, uv: [f64; 2], tangent: Option<[f64; 2]>) -> Node {
    Node { t, uv, tangent }
}

/// A Hermite span reproduces a cubic in `t` exactly: its middle is the
/// cubic's value there.
#[test]
fn a_hermite_span_reproduces_a_cubic() {
    let f = |t: f64| [t * t * t - 2.0 * t, 0.5 * t * t + t];
    let df = |t: f64| [3.0 * t * t - 2.0, t + 1.0];
    let (a, b) = (0.5, 2.0);
    let span = controls(&node(a, f(a), Some(df(a))), &node(b, f(b), Some(df(b))));
    for s in [0.25, 0.5, 0.75] {
        let at = bezier(&span, s);
        let expected = f(a + (b - a) * s);
        for axis in 0..2 {
            assert!((at[axis] - expected[axis]).abs() <= 1e-12, "{at:?} at {s}");
        }
    }
}

/// A node between two Hermite spans keeps a double knot and drops its own
/// point, which the neighbouring control points imply; a node beside a
/// straight span keeps a triple knot and its point. The knots follow the
/// edge parameter, also where it decreases along the coedge.
#[test]
fn spline_knots_keep_tangent_continuity_only_between_hermite_spans() {
    let nodes = [
        node(4.0, [0.0, 0.0], Some([1.0, 0.0])),
        node(3.0, [1.0, 0.0], Some([1.0, 1.0])),
        node(2.0, [2.0, 1.0], Some([0.0, 1.0])),
        node(1.0, [2.5, 2.0], None),
        node(0.0, [3.0, 3.0], Some([0.0, 1.0])),
    ];
    let curve = spline(&nodes).unwrap();
    assert_eq!(
        curve.knots,
        [0.0, 0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.5, 0.75, 0.75, 0.75, 1.0, 1.0, 1.0, 1.0]
    );
    assert_eq!(curve.control_points.len(), curve.knots.len() - 4);
    assert_eq!(curve.control_points.first(), Some(&[0.0, 0.0]));
    assert_eq!(curve.control_points.last(), Some(&[3.0, 3.0]));
    assert!(curve.control_points.contains(&[2.0, 1.0]));
    assert!(curve.control_points.contains(&[2.5, 2.0]));
    assert!(!curve.control_points.contains(&[1.0, 0.0]));
}

/// Nodes that span no edge parameter make no spline.
#[test]
fn nodes_with_no_parameter_span_make_no_spline() {
    let at = node(1.0, [0.0, 0.0], None);
    assert!(spline(&[at, at]).is_none());
    assert!(spline(&[at]).is_none());
}
