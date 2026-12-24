// SPDX-License-Identifier: Apache-2.0
//! The spline of a parameter curve has the points of the curve over the range.

use std::f64::consts::{FRAC_PI_2, TAU};

use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::pcurve_uv;
use crate::geometry::nurbs::solved::SplineFormError;
use crate::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, HarmonicPcurve, HyperbolaPcurve, HyperbolicPcurve, LinePcurve,
    OffsetPcurve, ParabolaPcurve, PcurveGeometry, PcurveNurbs, PlacedPcurve, TrimmedPcurve,
};
use crate::math::Point2;
use crate::transform::Transform2;

/// Relative distance within which a pcurve and its spline agree at a
/// parameter.
const EXACT_FORM_AGREEMENT: f64 = 1e-12;

const MAX_ARCS: u32 = 16;

fn point(geometry: &PcurveGeometry, parameter: f64) -> Point2 {
    pcurve_uv(Standard, geometry, parameter)
        .expect("the pcurve has a point")
        .get()
}

/// The spline of `geometry` over `range`, which has the point of `geometry` at
/// each parameter, by the arc of the pcurve where it has one.
#[track_caller]
fn assert_nurbs_equals(geometry: &PcurveGeometry, range: [f64; 2]) -> PcurveNurbs {
    let nurbs = geometry
        .to_nurbs(range, MAX_ARCS)
        .expect("the pcurve has a NURBS form");
    let knots = nurbs.knots().as_slice();
    assert_eq!([knots[0], knots[knots.len() - 1]], range);
    let arc = geometry.rational_arc(range);
    let spline = PcurveGeometry::Nurbs {
        nurbs: nurbs.clone(),
    };
    for step in 0..=8 {
        let parameter = range[0] + (range[1] - range[0]) * f64::from(step) / 8.0;
        let expected = point(geometry, parameter);
        let actual = point(
            &spline,
            arc.map_or(parameter, |arc| arc.parameter(parameter)),
        );
        let tolerance = EXACT_FORM_AGREEMENT * (1.0 + expected.u.abs().max(expected.v.abs()));
        assert!(
            (actual.u - expected.u).abs() <= tolerance
                && (actual.v - expected.v).abs() <= tolerance,
            "{geometry:?} at {parameter}: {actual:?} for {expected:?}"
        );
    }
    nurbs
}

fn line() -> PcurveGeometry {
    PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(1.0, -2.0), Point2::new(0.5, 3.0)).expect("a line"),
    )
}

fn circle() -> PcurveGeometry {
    PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(1.0, 2.0),
            Point2::new(0.6, 0.8),
            Point2::new(-0.8, 0.6),
            0.5,
        )
        .expect("a circle"),
    )
}

fn placed(basis: PcurveGeometry, rows: [[f64; 3]; 2]) -> PcurveGeometry {
    PcurveGeometry::Transformed(
        PlacedPcurve::try_new(
            Box::new(basis),
            Transform2::affine(rows).expect("a finite map"),
        )
        .expect("a placed pcurve"),
    )
}

fn trimmed(basis: PcurveGeometry, range: [f64; 2]) -> PcurveGeometry {
    PcurveGeometry::Trimmed(
        TrimmedPcurve::try_new(range, true, Box::new(basis)).expect("a trimmed pcurve"),
    )
}

#[test]
fn a_line_and_a_parabola_keep_their_parameter() {
    assert_nurbs_equals(&line(), [-3.0, 7.0]);
    let parabola = PcurveGeometry::Parabola(
        ParabolaPcurve::try_new(
            Point2::new(1.0, 2.0),
            Point2::new(0.6, 0.8),
            Point2::new(-0.8, 0.6),
            0.75,
        )
        .expect("a parabola"),
    );
    let nurbs = assert_nurbs_equals(&parabola, [-2.0, 3.0]);
    assert_eq!(nurbs.degree(), 2);
    assert!(nurbs.weights().is_none());
}

#[test]
fn conics_equal_their_rational_arcs() {
    let center = Point2::new(2.0, -1.0);
    let ellipse = PcurveGeometry::Ellipse(
        EllipsePcurve::try_new(
            center,
            Point2::new(0.0, 1.0),
            Point2::new(1.0, 0.0),
            3.0,
            1.0,
        )
        .expect("an ellipse"),
    );
    let harmonic = PcurveGeometry::Harmonic(
        HarmonicPcurve::try_new(center, Point2::new(1.0, 0.5), Point2::new(0.25, 2.0))
            .expect("a harmonic curve"),
    );
    for geometry in [circle(), ellipse, harmonic] {
        assert_nurbs_equals(&geometry, [0.25, 4.0]);
        let turn = assert_nurbs_equals(&geometry, [0.0, TAU]);
        let points = turn.control_points();
        assert_eq!(points.first(), points.last());
        assert_eq!(points.len(), 9);
    }
    let hyperbola = PcurveGeometry::Hyperbola(
        HyperbolaPcurve::try_new(
            center,
            Point2::new(0.6, 0.8),
            Point2::new(-0.8, 0.6),
            2.0,
            0.5,
        )
        .expect("a hyperbola"),
    );
    let hyperbolic = PcurveGeometry::Hyperbolic(
        HyperbolicPcurve::try_new(center, Point2::new(1.0, 0.5), Point2::new(0.25, 2.0))
            .expect("a hyperbolic curve"),
    );
    for geometry in [hyperbola, hyperbolic] {
        assert_nurbs_equals(&geometry, [-1.5, 2.0]);
    }
}

#[test]
fn trims_and_placements_keep_the_parameter_of_their_basis() {
    let rows = [[2.0, 0.5, 3.0], [0.0, -1.0, 4.0]];
    for basis in [line(), circle()] {
        let geometry = placed(trimmed(basis, [0.0, 1.0]), rows);
        assert_nurbs_equals(&geometry, [0.25, 0.75]);
        assert_nurbs_equals(&geometry, [-1.0, 2.0]);
    }
}

#[test]
fn a_spline_is_cut_to_the_range() {
    let nurbs = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0],
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 2.0),
            Point2::new(3.0, 1.0),
            Point2::new(4.0, 4.0),
        ],
        Some(vec![1.0, 2.0, 0.5, 1.0]),
        false,
    )
    .expect("a spline");
    let geometry = PcurveGeometry::Nurbs {
        nurbs: nurbs.clone(),
    };
    assert_eq!(geometry.to_nurbs([0.0, 2.0], 0), Ok(nurbs));
    assert_nurbs_equals(&geometry, [0.5, 1.75]);
    assert!(matches!(
        geometry.to_nurbs([0.5, 2.5], 0),
        Err(SplineFormError::Restriction(_))
    ));
}

#[test]
fn the_harmonic_axes_follow_the_placement() {
    let geometry = placed(circle(), [[0.0, -1.0, 3.0], [1.0, 0.0, 4.0]]);
    let [center, a, b] = geometry.harmonic_axes().expect("a placed circle");
    for (actual, expected) in [(center, [1.0, 5.0]), (a, [-0.4, 0.3]), (b, [-0.3, -0.4])] {
        assert!(
            (actual.u - expected[0]).abs() <= EXACT_FORM_AGREEMENT
                && (actual.v - expected[1]).abs() <= EXACT_FORM_AGREEMENT,
            "{actual:?} for {expected:?}"
        );
    }
    assert_eq!(line().harmonic_axes(), None);
}

#[test]
fn a_pcurve_without_an_exact_form_is_refused() {
    assert!(matches!(
        circle().to_nurbs([0.0, TAU + FRAC_PI_2], 4),
        Err(SplineFormError::Arcs { max_arcs: 4, .. })
    ));
    for range in [
        [1.0, 1.0],
        [2.0, 1.0],
        [0.0, f64::INFINITY],
        [f64::NAN, 1.0],
    ] {
        assert!(matches!(
            line().to_nurbs(range, MAX_ARCS),
            Err(SplineFormError::EmptyRange { .. })
        ));
    }
    let offset = PcurveGeometry::Offset(
        OffsetPcurve::try_new(0.25, Box::new(circle())).expect("an offset pcurve"),
    );
    assert_eq!(
        offset.to_nurbs([0.0, 1.0], MAX_ARCS),
        Err(SplineFormError::Kind)
    );
}
