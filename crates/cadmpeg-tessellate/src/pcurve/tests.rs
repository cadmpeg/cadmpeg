// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::pcurve::trace::TraceNode;
use cadmpeg_ir::math::Point2;

use super::unit_spline;

fn node(t: f64, uv: [f64; 2], tangent: Option<[f64; 2]>) -> TraceNode {
    TraceNode {
        t,
        uv: Point2::new(uv[0], uv[1]),
        tangent: tangent.map(|[u, v]| Point2::new(u, v)),
    }
}

/// The knots follow the edge parameter, also where it decreases along the
/// coedge.
#[test]
fn a_derived_pcurve_runs_from_zero_to_one_along_its_coedge() {
    let nodes = [
        node(4.0, [0.0, 0.0], Some([1.0, 0.0])),
        node(3.0, [1.0, 0.0], Some([1.0, 1.0])),
        node(2.0, [2.0, 1.0], Some([0.0, 1.0])),
        node(1.0, [2.5, 2.0], None),
        node(0.0, [3.0, 3.0], Some([0.0, 1.0])),
    ];
    let curve = unit_spline(&nodes).unwrap();
    assert_eq!(
        curve.knots,
        [0.0, 0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.5, 0.75, 0.75, 0.75, 1.0, 1.0, 1.0, 1.0]
    );
    assert_eq!(curve.control_points.len(), curve.knots.len() - 4);
    assert_eq!(curve.control_points.first(), Some(&[0.0, 0.0]));
    assert_eq!(curve.control_points.last(), Some(&[3.0, 3.0]));
    // A tangent by the edge parameter points against the coedge here.
    assert_eq!(curve.control_points[1], [-1.0 / 3.0, 0.0]);
}

/// Nodes that span no edge parameter make no spline.
#[test]
fn nodes_with_no_parameter_span_make_no_spline() {
    let at = node(1.0, [0.0, 0.0], None);
    assert!(unit_spline(&[at, at]).is_none());
    assert!(unit_spline(&[at]).is_none());
}
