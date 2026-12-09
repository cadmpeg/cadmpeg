// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_6, PI, TAU};

use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use crate::brep::CurveCarrier;

const EPS_ANGLE: f64 = 1.0e-12;
const EPS_PARAMETER_MM: f64 = 1.0e-9;

fn wrapper(geometry: SolvedCurveGeometry, range: [f64; 2]) -> CurveCarrier {
    CurveCarrier {
        attr: 31,
        offset: 0,
        end: 0,
        geometry: CurveGeometry::Solved(geometry),
        parameter_range: Some(cadmpeg_ir::units::FiniteVector::new(range).unwrap()),
        marker_reversed: None,
    }
}

/// A unit circle about the z axis whose parameter is the angle from +x
/// toward +y, bounded to `range`.
fn circle(range: [f64; 2]) -> CurveCarrier {
    wrapper(
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        ),
        range,
    )
}

fn on_circle(angle: f64) -> Point3 {
    Point3::new(angle.cos(), angle.sin(), 0.0)
}

fn contained(carrier: &CurveCarrier, [start, end]: [Point3; 2]) -> Option<([f64; 2], bool)> {
    super::wrapper_contained_range(carrier, Some([start, end]), [None, None])
}

fn assert_range(actual: [f64; 2], expected: [f64; 2], eps: f64) {
    assert!(
        (actual[0] - expected[0]).abs() <= eps && (actual[1] - expected[1]).abs() <= eps,
        "{actual:?} is not {expected:?}"
    );
}

#[test]
fn a_circle_edge_takes_the_arc_that_the_wrapper_range_holds() {
    let carrier = circle([0.0, FRAC_PI_2]);
    let (range, reversed) =
        contained(&carrier, [on_circle(FRAC_PI_6), on_circle(FRAC_PI_3)]).expect("held arc");
    assert_range(range, [FRAC_PI_6, FRAC_PI_3], EPS_ANGLE);
    assert!(!reversed);
    let (range, reversed) =
        contained(&carrier, [on_circle(FRAC_PI_3), on_circle(FRAC_PI_6)]).expect("held arc");
    assert_range(range, [FRAC_PI_6, FRAC_PI_3], EPS_ANGLE);
    assert!(reversed);
}

#[test]
fn a_circle_range_across_the_seam_holds_the_arc_across_it() {
    let carrier = circle([3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2]);
    let (range, reversed) =
        contained(&carrier, [on_circle(-FRAC_PI_6), on_circle(FRAC_PI_6)]).expect("held arc");
    assert_range(range, [TAU - FRAC_PI_6, TAU + FRAC_PI_6], EPS_ANGLE);
    assert!(!reversed);
}

#[test]
fn a_circle_range_that_holds_both_arcs_or_neither_gives_no_range() {
    let whole = circle([0.0, TAU]);
    assert!(contained(&whole, [on_circle(FRAC_PI_6), on_circle(FRAC_PI_3)]).is_none());
    let quarter = circle([0.0, FRAC_PI_2]);
    assert!(contained(&quarter, [on_circle(FRAC_PI_6), on_circle(PI)]).is_none());
}

#[test]
fn a_line_edge_inside_the_wrapper_range_runs_by_its_vertex_parameters() {
    // The stored line parameter is in metres; the range [0, 4] mm.
    let carrier = wrapper(
        SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        ),
        [0.0, 0.004],
    );
    let at = |x: f64| Point3::new(x, 0.0, 0.0);
    let (range, reversed) = contained(&carrier, [at(3.0), at(1.0)]).expect("held segment");
    assert_range(range, [1.0, 3.0], EPS_PARAMETER_MM);
    assert!(reversed);
    let (range, reversed) = contained(&carrier, [at(1.0), at(3.0)]).expect("held segment");
    assert_range(range, [1.0, 3.0], EPS_PARAMETER_MM);
    assert!(!reversed);
    assert!(contained(&carrier, [at(1.0), at(5.0)]).is_none());
    assert!(contained(&carrier, [at(1.0), Point3::new(3.0, 1.0, 0.0)]).is_none());
}

#[test]
fn a_circle_arc_outside_the_wrapper_range_gives_no_range() {
    let carrier = circle([0.0, FRAC_PI_2]);
    // Both vertices lie outside the range and the arc between them is
    // shorter than the range.
    assert!(contained(&carrier, [on_circle(PI), on_circle(PI + PI / 4.0)]).is_none());
    assert!(contained(&carrier, [on_circle(PI + PI / 4.0), on_circle(PI)]).is_none());
    // One vertex lies inside the range and the other past its high end.
    assert!(contained(&carrier, [on_circle(FRAC_PI_6), on_circle(2.0 * FRAC_PI_3)]).is_none());
    assert!(contained(&carrier, [on_circle(2.0 * FRAC_PI_3), on_circle(FRAC_PI_6)]).is_none());
    // One vertex lies just below the range start.
    assert!(contained(&carrier, [on_circle(-FRAC_PI_6), on_circle(FRAC_PI_6)]).is_none());
}
