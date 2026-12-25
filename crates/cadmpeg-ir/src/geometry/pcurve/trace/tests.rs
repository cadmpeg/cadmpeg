// SPDX-License-Identifier: Apache-2.0

use std::convert::Infallible;

use super::*;

fn node(t: f64, uv: [f64; 2], tangent: Option<[f64; 2]>) -> TraceNode {
    TraceNode {
        t,
        uv: Point2::new(uv[0], uv[1]),
        tangent: tangent.map(|[u, v]| Point2::new(u, v)),
    }
}

#[test]
fn a_parameter_rate_gives_the_closest_direction_of_the_tangent_plane() {
    let du = Vector3::new(2.0, 0.0, 0.0);
    let dv = Vector3::new(1.0, 4.0, 0.0);
    // 3·du − 0.5·dv, with a part along the normal that no step reaches.
    let along = Vector3::new(5.5, -2.0, 7.0);
    let rate = parameter_rate([du, dv], along).expect("a tangent plane");
    assert!((rate.u - 3.0).abs() < 1e-15 && (rate.v + 0.5).abs() < 1e-15);
    assert_eq!(parameter_rate([du, du], along), None);
    assert_eq!(
        parameter_rate([du, Vector3::new(0.0, 0.0, 0.0)], along),
        None
    );
}

/// A Hermite span reproduces a cubic in `t` exactly: its middle is the
/// cubic's value there.
#[test]
fn a_hermite_span_reproduces_a_cubic() {
    let f = |t: f64| [t * t * t - 2.0 * t, 0.5 * t * t + t];
    let df = |t: f64| [3.0 * t * t - 2.0, t + 1.0];
    let (a, b) = (0.5, 2.0);
    let span = TraceSpan::between(&node(a, f(a), Some(df(a))), &node(b, f(b), Some(df(b))));
    for s in [0.25, 0.5, 0.75] {
        let (at, along) = (span.point(s), span.direction(s));
        let t = a + (b - a) * s;
        assert_eq!(span.parameter(s), t);
        for (found, expected) in [
            (at.u, f(t)[0]),
            (at.v, f(t)[1]),
            (along.u, (b - a) * df(t)[0]),
            (along.v, (b - a) * df(t)[1]),
        ] {
            assert!(
                (found - expected).abs() <= 1e-12,
                "{found} {expected} at {s}"
            );
        }
    }
}

/// A node between two Hermite spans keeps a double knot and drops its own
/// point, which the neighbouring control points imply; a node beside a
/// straight span keeps a triple knot and its point.
#[test]
fn spline_knots_keep_tangent_continuity_only_between_hermite_spans() {
    let nodes = [
        node(0.0, [0.0, 0.0], Some([1.0, 0.0])),
        node(1.0, [1.0, 0.0], Some([1.0, 1.0])),
        node(2.0, [2.0, 1.0], Some([0.0, 1.0])),
        node(3.0, [2.5, 2.0], None),
        node(4.0, [3.0, 3.0], Some([0.0, 1.0])),
    ];
    let curve = spline(&nodes).unwrap();
    assert_eq!(
        curve.knots().iter().copied().collect::<Vec<_>>(),
        [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 4.0, 4.0, 4.0, 4.0]
    );
    let poles: Vec<Point2> = curve
        .control_points()
        .iter()
        .map(|pole| pole.get())
        .collect();
    assert_eq!(poles.first(), Some(&Point2::new(0.0, 0.0)));
    assert_eq!(poles.last(), Some(&Point2::new(3.0, 3.0)));
    assert!(poles.contains(&Point2::new(2.0, 1.0)));
    assert!(poles.contains(&Point2::new(2.5, 2.0)));
    assert!(!poles.contains(&Point2::new(1.0, 0.0)));
    for at in &nodes {
        let point = crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &crate::geometry::pcurve::PcurveGeometry::Nurbs {
                nurbs: curve.clone(),
            },
            at.t,
        )
        .unwrap();
        assert!((point.u - at.uv.u).abs() + (point.v - at.uv.v).abs() < 1e-12);
    }
}

#[test]
fn nodes_out_of_order_make_no_spline() {
    let at = node(1.0, [0.0, 0.0], None);
    assert!(spline(&[at, at]).is_none());
    assert!(spline(&[at]).is_none());
}

const LIMITS: TraceLimits = TraceLimits {
    gap: 1e-3,
    depth: 8,
    nodes: 1000,
};

/// The trace of `v = f(u)` over `[0, 1]`, whose curve lies `off` above its
/// surface.
fn graph(f: fn(f64) -> f64, slopes: [f64; 2], off: f64, limits: TraceLimits) -> Trace {
    let ends = [
        node(0.0, [0.0, f(0.0)], Some([1.0, slopes[0]])),
        node(1.0, [1.0, f(1.0)], Some([1.0, slopes[1]])),
    ];
    trace(
        &ends,
        limits,
        |span, fraction| {
            let across = span.point(fraction).v - f(span.parameter(fraction));
            Ok::<_, Infallible>((across * across + off * off).sqrt())
        },
        |span| {
            let t = span.parameter(0.5);
            let slope = (f(t + 1e-6) - f(t - 1e-6)) / 2e-6;
            Ok(Some((node(t, [t, f(t)], Some([1.0, slope])), off)))
        },
    )
    .unwrap()
}

/// The error of the first span is odd about its middle, where it vanishes.
#[test]
fn an_error_that_vanishes_at_the_middle_divides_a_span() {
    let odd = |t: f64| (t - 0.5).powi(5);
    let slope = 5.0 * 0.5_f64.powi(4);
    let ends = [
        node(0.0, [0.0, odd(0.0)], Some([1.0, slope])),
        node(1.0, [1.0, odd(1.0)], Some([1.0, slope])),
    ];
    assert_eq!(
        TraceSpan::between(&ends[0], &ends[1]).point(0.5).v,
        odd(0.5)
    );
    let traced = graph(odd, [slope; 2], 0.0, LIMITS);
    assert!(traced.nodes.len() > 2);
}

#[test]
fn a_curve_off_its_surface_is_not_divided_for_that_distance() {
    let flat = graph(|_| 0.0, [0.0; 2], 0.5, LIMITS);
    assert_eq!(flat.nodes.len(), 2);
    assert_eq!(flat.off, 0.5);
}

#[test]
fn a_trace_stops_at_its_limits() {
    let step = |t: f64| if t < 0.3 { 0.0 } else { 1.0 };
    let deep = graph(step, [0.0; 2], 0.0, LIMITS);
    assert!(
        deep.nodes.len() > 9 && deep.nodes.len() < 60,
        "{}",
        deep.nodes.len()
    );
    let few = graph(step, [0.0; 2], 0.0, TraceLimits { nodes: 5, ..LIMITS });
    assert_eq!(few.nodes.len(), 5);
}
