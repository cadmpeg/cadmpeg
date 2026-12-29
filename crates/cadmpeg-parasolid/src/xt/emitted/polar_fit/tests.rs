// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::pcurve::{
    PcurveGeometry, PolarHarmonicPcurve, PolarNurbsPole, PolarNurbsPoles, PolarPcurveNurbs,
};
use cadmpeg_ir::math::Point2;

use super::{fitted_polar_pcurve, polar_fit_departure, EPS_POLAR_FIT_RELATIVE};

const SAMPLES: u32 = 257;

const DENSE_SAMPLE_FACTOR: f64 = 2.0;

fn uv(geometry: &PcurveGeometry, parameter: f64) -> Point2 {
    cadmpeg_ir::eval::decode::pcurve_uv(EvaluationAdmission::Standard, geometry, parameter)
        .expect("the curve has a value")
        .get()
}

fn assert_fits(source: &PcurveGeometry, fitted: &PcurveGeometry, interval: [f64; 2]) {
    let mut previous: Option<f64> = None;
    for index in 0..SAMPLES {
        let parameter =
            interval[0] + (interval[1] - interval[0]) * f64::from(index) / f64::from(SAMPLES - 1);
        let expected = uv(source, parameter);
        let actual = uv(fitted, parameter);
        let turn = (expected.u - actual.u) / TAU;
        let angle_error = (expected.u - actual.u - TAU * turn.round()).abs();
        assert!(
            angle_error
                <= DENSE_SAMPLE_FACTOR
                    * EPS_POLAR_FIT_RELATIVE
                    * expected.u.abs().max(actual.u.abs()).max(1.0),
            "u at {parameter}: {} against {}",
            actual.u,
            expected.u
        );
        assert!(
            (expected.v - actual.v).abs()
                <= DENSE_SAMPLE_FACTOR
                    * EPS_POLAR_FIT_RELATIVE
                    * expected.v.abs().max(actual.v.abs()).max(1.0),
            "v at {parameter}: {} against {}",
            actual.v,
            expected.v
        );
        if let Some(previous) = previous {
            assert!((actual.u - previous).abs() < PI, "u jumps at {parameter}");
        }
        previous = Some(actual.u);
    }
}

fn harmonic(radius: f64, phase: f64, axial_cos: f64, axial_sin: f64) -> PcurveGeometry {
    PcurveGeometry::PolarHarmonic(
        PolarHarmonicPcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(radius * phase.cos(), radius * phase.sin()),
            Point2::new(-radius * phase.sin(), radius * phase.cos()),
            4.0,
            axial_cos,
            axial_sin,
        )
        .expect("a polar harmonic"),
    )
}

#[test]
fn a_polar_harmonic_ellipse_is_fitted_on_its_parameter() {
    let source = harmonic(12.5, 0.3, 7.0, -5.0);
    let interval = [0.25, 5.5];
    let fitted = fitted_polar_pcurve(&source, interval)
        .expect("no resource refusal")
        .expect("a fitted curve");
    let PcurveGeometry::Nurbs { nurbs } = &fitted else {
        panic!("the fit is a B-curve");
    };
    assert!(nurbs.weights().is_none());
    assert_eq!(nurbs.knots().first().copied(), Some(interval[0]));
    assert_eq!(nurbs.knots().last().copied(), Some(interval[1]));
    assert_fits(&source, &fitted, interval);
}

#[test]
fn a_fitted_angle_is_continuous_across_the_polar_branch_cut() {
    let source = harmonic(3.0, PI - 0.5, 0.0, 2.0);
    let interval = [0.0, 1.0];
    let fitted = fitted_polar_pcurve(&source, interval)
        .expect("no resource refusal")
        .expect("a fitted curve");
    assert_fits(&source, &fitted, interval);
    let end = uv(&fitted, interval[1]).u;
    assert!((end - (PI + 0.5)).abs() <= EPS_POLAR_FIT_RELATIVE * PI);
}

#[test]
fn the_departure_of_a_fit_bounds_its_distance_on_the_cylinder() {
    let radius = 5.0e4;
    let source = harmonic(radius, 0.3, 7.0e4, -5.0e4);
    let interval = [0.25, 5.5];
    let fitted = fitted_polar_pcurve(&source, interval)
        .expect("no resource refusal")
        .expect("a fitted curve");
    let departure = polar_fit_departure(&fitted, radius);
    for index in 0..SAMPLES {
        let parameter =
            interval[0] + (interval[1] - interval[0]) * f64::from(index) / f64::from(SAMPLES - 1);
        let (expected, actual) = (uv(&source, parameter), uv(&fitted, parameter));
        let turn = expected.u - actual.u;
        let around = radius * (turn - TAU * (turn / TAU).round());
        let along = expected.v - actual.v;
        assert!(around.hypot(along) <= DENSE_SAMPLE_FACTOR * departure);
    }
}

fn half_turn(axial: [f64; 5]) -> PcurveGeometry {
    let radial = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, FRAC_1_SQRT_2),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, FRAC_1_SQRT_2),
        (-1.0, 0.0, 1.0),
    ];
    let poles = radial
        .iter()
        .zip(axial)
        .map(|(&(u, v, _), axial)| PolarNurbsPole {
            radial: Point2::new(u, v),
            axial,
        })
        .collect();
    let weights = radial.iter().map(|&(_, _, weight)| weight).collect();
    let poles = PolarNurbsPoles::from_lanes(poles, Some(weights)).expect("paired lanes");
    let nurbs = PolarPcurveNurbs::new(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        poles,
        false,
    )
    .expect("a polar NURBS");
    PcurveGeometry::PolarNurbs { nurbs }
}

#[test]
fn a_polar_nurbs_is_fitted_on_its_parameter_across_its_knots() {
    let source = half_turn([0.0, 3.0, -1.0, 2.0, 5.0]);
    let interval = [0.2, 1.9];
    let fitted = fitted_polar_pcurve(&source, interval)
        .expect("no resource refusal")
        .expect("a fitted curve");
    let PcurveGeometry::Nurbs { nurbs } = &fitted else {
        panic!("the fit is a B-curve");
    };
    assert!(nurbs.knots().as_slice().contains(&1.0));
    assert_fits(&source, &fitted, interval);
}
