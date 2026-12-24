// SPDX-License-Identifier: Apache-2.0

use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{curve_point, pcurve_uv};
use crate::geometry::analytic::{
    CircleCurve, EllipseCurve, HyperbolaCurve, LineCurve, ParabolaCurve,
};
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, HarmonicPcurve, HyperbolaPcurve, HyperbolicPcurve, LinePcurve,
    OffsetPcurve, ParabolaPcurve, PcurveGeometry, PcurveNurbs, PlacedPcurve, PolarHarmonicPcurve,
    PolarNurbsPole, PolarPcurveNurbs, SphericalGreatCirclePcurve, TrimmedPcurve,
};
use crate::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
use crate::geometry::{CurveGeometry, InlineCurve, PlacedCurve, SolvedCurveGeometry};
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::transform::{Transform, Transform2};

const AGREEMENT: f64 = 1.0e-12;

fn reversed(pcurve: &PcurveGeometry, range: [f64; 2]) -> Option<PcurveGeometry> {
    pcurve.reversed_in_range(range.map(|end| FiniteReal::new(end).expect("a finite range")))
}

fn uv(pcurve: &PcurveGeometry, parameter: f64) -> Point2 {
    pcurve_uv(Standard, pcurve, parameter)
        .expect("the pcurve has a point")
        .get()
}

/// Asserts that the reversed `pcurve` has at `t` the point of `pcurve` at
/// `start + end - t`, and that a second reversal gives `pcurve` back.
fn assert_reversed_over(pcurve: &PcurveGeometry, [start, end]: [f64; 2]) -> PcurveGeometry {
    let once = reversed(pcurve, [start, end]).expect("a reversed pcurve");
    let twice = reversed(&once, [start, end]).expect("a pcurve reversed two times");
    for step in 0..=4 {
        let parameter = start + (end - start) * f64::from(step) / 4.0;
        for (actual, expected) in [
            (uv(&once, parameter), uv(pcurve, start + end - parameter)),
            (uv(&twice, parameter), uv(pcurve, parameter)),
        ] {
            assert!(
                (actual.u - expected.u).abs() < AGREEMENT
                    && (actual.v - expected.v).abs() < AGREEMENT,
                "{pcurve:?} at {parameter}: {actual:?} is not {expected:?}"
            );
        }
    }
    once
}

fn line() -> PcurveGeometry {
    PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(1.0, 3.0), Point2::new(2.0, -1.0)).expect("a line"),
    )
}

fn parabola() -> PcurveGeometry {
    PcurveGeometry::Parabola(
        ParabolaPcurve::try_new(
            Point2::new(2.0, 3.0),
            Point2::new(0.6, 0.8),
            Point2::new(-0.8, 0.6),
            0.75,
        )
        .expect("a parabola"),
    )
}

fn ellipse() -> PcurveGeometry {
    PcurveGeometry::Ellipse(
        EllipsePcurve::try_new(
            Point2::new(2.0, 3.0),
            Point2::new(0.6, 0.8),
            Point2::new(-0.8, 0.6),
            4.0,
            2.0,
        )
        .expect("an ellipse"),
    )
}

fn hyperbola() -> PcurveGeometry {
    PcurveGeometry::Hyperbola(
        HyperbolaPcurve::try_new(
            Point2::new(-3.0, 5.0),
            Point2::new(0.8, -0.6),
            Point2::new(0.6, 0.8),
            2.5,
            1.25,
        )
        .expect("a hyperbola"),
    )
}

fn nurbs() -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            2,
            vec![-2.0, -2.0, -2.0, 2.0, 2.0, 2.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 2.0),
                Point2::new(3.0, 1.0),
            ],
            Some(vec![1.0, 2.0, 1.5]),
            false,
        )
        .expect("a rational quadratic"),
    }
}

fn pcurves() -> Vec<PcurveGeometry> {
    let polar_pole = |angle: f64, axial| PolarNurbsPole {
        radial: Point2::new(angle.cos(), angle.sin()),
        axial,
    };
    vec![
        line(),
        parabola(),
        ellipse(),
        hyperbola(),
        nurbs(),
        PcurveGeometry::Circle(
            CirclePcurve::try_new(
                Point2::new(1.0, -2.0),
                Point2::new(0.6, 0.8),
                Point2::new(0.8, -0.6),
                3.0,
            )
            .expect("a circle"),
        ),
        PcurveGeometry::Harmonic(
            HarmonicPcurve::try_new(
                Point2::new(0.5, 0.25),
                Point2::new(1.0, 2.0),
                Point2::new(-3.0, 0.5),
            )
            .expect("a harmonic curve"),
        ),
        PcurveGeometry::Hyperbolic(
            HyperbolicPcurve::try_new(
                Point2::new(0.5, 0.25),
                Point2::new(1.0, 2.0),
                Point2::new(-3.0, 0.5),
            )
            .expect("a hyperbolic curve"),
        ),
        PcurveGeometry::PolarHarmonic(
            PolarHarmonicPcurve::try_new(
                Point2::new(5.0, 0.0),
                Point2::new(1.0, 0.5),
                Point2::new(-0.5, 1.0),
                2.0,
                0.75,
                -1.25,
            )
            .expect("a polar harmonic curve"),
        ),
        PcurveGeometry::PolarNurbs {
            nurbs: PolarPcurveNurbs::from_lanes(
                2,
                vec![-2.0, -2.0, -2.0, 2.0, 2.0, 2.0],
                vec![
                    polar_pole(0.5, 1.0),
                    polar_pole(1.0, 4.0),
                    polar_pole(1.5, 3.0),
                ],
                Some(vec![1.0, 0.5, 1.0]),
                false,
            )
            .expect("a polar quadratic"),
        },
        PcurveGeometry::SphericalGreatCircle(
            SphericalGreatCirclePcurve::try_new(0.25, 1.0, 0.75, 0.5).expect("a great circle"),
        ),
        PcurveGeometry::Offset(
            OffsetPcurve::try_new(1.25, Box::new(parabola())).expect("an offset"),
        ),
        PcurveGeometry::Transformed(
            PlacedPcurve::try_new(
                Box::new(ellipse()),
                Transform2::affine([[0.0, -2.0, 1.0], [2.0, 0.0, 3.0]]).expect("a placement"),
            )
            .expect("a placed ellipse"),
        ),
        PcurveGeometry::Trimmed(
            TrimmedPcurve::try_new([0.0, 1.0], true, Box::new(line())).expect("a trim"),
        ),
    ]
}

#[test]
fn a_reversed_pcurve_has_the_same_points_in_the_opposite_order() {
    for range in [[0.25, 1.75], [-1.5, 1.5], [-2.0, 0.5]] {
        for pcurve in pcurves() {
            assert_reversed_over(&pcurve, range);
        }
    }
}

#[test]
fn a_conic_keeps_its_form_only_when_the_reversal_is_about_zero() {
    let form = |pcurve: &PcurveGeometry, range| assert_reversed_over(pcurve, range);
    let about_zero = [-1.5, 1.5];
    assert!(matches!(
        form(&ellipse(), about_zero),
        PcurveGeometry::Ellipse(_)
    ));
    assert!(matches!(
        form(&parabola(), about_zero),
        PcurveGeometry::Parabola(_)
    ));
    assert!(matches!(
        form(&hyperbola(), about_zero),
        PcurveGeometry::Hyperbola(_)
    ));
    let elsewhere = [0.25, 1.75];
    assert!(matches!(
        form(&ellipse(), elsewhere),
        PcurveGeometry::Harmonic(_)
    ));
    assert!(matches!(
        form(&hyperbola(), elsewhere),
        PcurveGeometry::Hyperbolic(_)
    ));
    let PcurveGeometry::Nurbs { nurbs } = form(&parabola(), elsewhere) else {
        panic!("a reversed parabola is a quadratic");
    };
    assert_eq!(nurbs.degree(), 2);
    assert!(nurbs.weights().is_none());
}

#[test]
fn an_offset_pcurve_reverses_its_basis_and_its_side() {
    let offset =
        PcurveGeometry::Offset(OffsetPcurve::try_new(2.5, Box::new(line())).expect("an offset"));
    let PcurveGeometry::Offset(turned) = assert_reversed_over(&offset, [2.0, 6.0]) else {
        panic!("a reversed offset is an offset");
    };
    assert_eq!(turned.distance().get(), -2.5);
    assert_eq!(uv(turned.basis(), 2.0), uv(&line(), 6.0));
}

#[test]
fn a_trimmed_pcurve_reflects_its_interval() {
    let trimmed = PcurveGeometry::Trimmed(
        TrimmedPcurve::try_new([0.0, 10.0], true, Box::new(line())).expect("a trim"),
    );
    let PcurveGeometry::Trimmed(turned) = assert_reversed_over(&trimmed, [2.0, 6.0]) else {
        panic!("a reversed trim is a trim");
    };
    assert_eq!(turned.parameter_range().endpoints(), [-2.0, 8.0]);
    assert!(turned.same_sense());
}

#[test]
fn a_reversal_does_not_need_a_finite_sum_of_the_ends() {
    let range = [1e308, 1.4e308];
    let nurbs = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![range[0], range[0], range[1], range[1]],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)],
            None,
            false,
        )
        .expect("a line"),
    };
    let turned = reversed(&nurbs, range).expect("a reversed line");
    assert_eq!(uv(&turned, range[0]), Point2::new(1.0, 1.0));
    assert_eq!(uv(&turned, range[1]), Point2::new(0.0, 0.0));
    assert_eq!(reversed(&turned, range), Some(nurbs));

    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(0.5, 0.0)).expect("a line"),
    );
    let Some(PcurveGeometry::Line(turned)) = reversed(&line, range) else {
        panic!("a reversed line is a line");
    };
    assert_eq!(*turned.origin().as_raw(), Point2::new(1.2e308, 0.0));
    assert_eq!(*turned.direction().as_raw(), Point2::new(-0.5, 0.0));
}

#[test]
fn a_reversed_parabola_keeps_large_values_finite() {
    let pcurve = PcurveGeometry::Parabola(
        ParabolaPcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            1e200,
        )
        .expect("a parabola"),
    );
    let turned = reversed(&pcurve, [1e200, 2e200]).expect("a reversed parabola");
    for step in [0.0, 0.5, 1.0] {
        let actual = uv(&turned, (1.0 + step) * 1e200);
        let expected = uv(&pcurve, (2.0 - step) * 1e200);
        assert!((actual.u / expected.u - 1.0).abs() < 64.0 * f64::EPSILON);
        assert!((actual.v / expected.v - 1.0).abs() < 64.0 * f64::EPSILON);
    }
}

#[test]
fn hyperbolic_terms_stay_finite_at_large_parameters() {
    const RADIUS: f64 = 1e-10;
    for pcurve in [
        PcurveGeometry::Hyperbola(
            HyperbolaPcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                RADIUS,
                RADIUS,
            )
            .expect("a hyperbola"),
        ),
        PcurveGeometry::Hyperbolic(
            HyperbolicPcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(RADIUS, 0.0),
                Point2::new(0.0, RADIUS),
            )
            .expect("a hyperbolic curve"),
        ),
    ] {
        let Some(PcurveGeometry::Hyperbolic(turned)) = reversed(&pcurve, [359.0, 361.0]) else {
            panic!("hyperbolic terms");
        };
        // exp(720)/2 * RADIUS, evaluated independently through logarithms.
        let expected = (720.0 + RADIUS.ln() - std::f64::consts::LN_2).exp();
        for term in [
            turned.cosine().u,
            turned.cosine().v,
            -turned.sine().u,
            -turned.sine().v,
        ] {
            assert!((term / expected - 1.0).abs() < 512.0 * f64::EPSILON);
        }
    }
}

fn curves() -> Vec<SolvedCurveGeometry> {
    let vertex = Point3::new(1.0, 2.0, 3.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(0.6, 0.8, 0.0);
    let points = || {
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(3.0, 1.0, 4.0),
        ]
    };
    let polyline = |samples| {
        SolvedCurveGeometry::Polyline(PolylineCurve::new(samples, 0.1).expect("a polyline"))
    };
    let parabola = SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(vertex, axis, reference, 0.75).expect("a parabola"),
    );
    vec![
        SolvedCurveGeometry::Line(LineCurve::try_new(vertex, reference).expect("a line")),
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(vertex, axis, reference, 2.0).expect("a circle"),
        ),
        SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(vertex, axis, reference, 3.0, 2.0).expect("an ellipse"),
        ),
        parabola.clone(),
        SolvedCurveGeometry::Hyperbola(
            HyperbolaCurve::try_new(vertex, axis, reference, 2.0, 3.0).expect("a hyperbola"),
        ),
        SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 2.0, 2.0, 2.0],
                points(),
                Some(vec![1.0, 2.0, 1.5]),
                false,
            )
            .expect("a rational quadratic"),
        ),
        polyline(PolylineSamples::Unparameterized {
            points: points().try_into().expect("samples"),
        }),
        polyline(PolylineSamples::Parameterized {
            vertices: points()
                .into_iter()
                .zip([0.0, 0.5, 2.0])
                .map(|(point, parameter)| PolylineVertex { parameter, point })
                .collect::<Vec<_>>()
                .try_into()
                .expect("samples"),
        }),
        SolvedCurveGeometry::Transformed(
            PlacedCurve::try_new(
                Box::new(parabola),
                Transform::affine([
                    [0.0, -1.0, 0.0, 5.0],
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, -2.0],
                ])
                .expect("a placement"),
            )
            .expect("a placed parabola"),
        ),
    ]
}

#[test]
fn a_reversed_curve_has_at_minus_t_the_point_it_had_at_t() {
    for curve in curves() {
        let mut turned = curve.clone();
        turned.reverse_parameterization().expect("a reversed curve");
        let mut inline = InlineCurve::from_solved(&curve).expect("an inline curve");
        inline
            .reverse_parameterization()
            .expect("a reversed inline curve");
        assert_eq!(InlineCurve::from_solved(&turned), Some(inline));
        let [curve, turned] = [curve, turned].map(CurveGeometry::Solved);
        for parameter in [0.0, 0.5, 1.25, 2.0] {
            let at = |curve, parameter| {
                curve_point(Standard, curve, parameter)
                    .expect("the curve has a point")
                    .get()
            };
            let distance = Point3::distance(at(&turned, -parameter), at(&curve, parameter));
            assert!(distance < AGREEMENT, "{curve:?} at {parameter}");
        }
    }
}

#[test]
fn a_curve_that_is_not_decoded_does_not_reverse() {
    let mut curve = SolvedCurveGeometry::Unknown { record: None };
    assert_eq!(curve.reverse_parameterization(), None);
    assert_eq!(curve, SolvedCurveGeometry::Unknown { record: None });
}
