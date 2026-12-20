// SPDX-License-Identifier: Apache-2.0

use crate::eval::pcurve_tangent;
use crate::math::portable::Portable;

use crate::eval::pcurve_uv_differential;
use crate::eval::EvaluationFailure;
use crate::geometry::pcurve::PcurveGeometry;
use crate::math::Point2;
use crate::transform::Transform2;

#[test]
fn analytic_pcurves_preserve_angular_parameterization() {
    let circle = PcurveGeometry::Circle(
        crate::geometry::pcurve::CirclePcurve::try_new(
            Point2::new(2.0, 3.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, -1.0),
            4.0,
        )
        .unwrap(),
    );
    let ellipse = PcurveGeometry::Ellipse(
        crate::geometry::pcurve::EllipsePcurve::try_new(
            Point2::new(2.0, 3.0),
            Point2::new(0.0, 1.0),
            Point2::new(-1.0, 0.0),
            4.0,
            2.0,
        )
        .unwrap(),
    );
    let polar = PcurveGeometry::PolarHarmonic(
        crate::geometry::pcurve::PolarHarmonicPcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(2.0, 0.0),
            Point2::new(0.0, 2.0),
            3.0,
            4.0,
            0.0,
        )
        .unwrap(),
    );
    let polar_nurbs = PcurveGeometry::PolarNurbs {
        nurbs: crate::geometry::pcurve::PolarPcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                crate::geometry::pcurve::PolarNurbsPole {
                    radial: Point2::new(2.0, 0.0),
                    axial: 3.0,
                },
                crate::geometry::pcurve::PolarNurbsPole {
                    radial: Point2::new(2.0, 2.0),
                    axial: 4.0,
                },
                crate::geometry::pcurve::PolarNurbsPole {
                    radial: Point2::new(0.0, 2.0),
                    axial: 5.0,
                },
            ],
            Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
            false,
        )
        .unwrap(),
    };

    let circle_tangent = pcurve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &circle,
        std::f64::consts::FRAC_PI_2,
    )
    .expect("circle tangent");
    let circle = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &circle,
        std::f64::consts::FRAC_PI_2,
    )
    .expect("circle evaluates");
    let ellipse = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &ellipse,
        std::f64::consts::FRAC_PI_2,
    )
    .expect("ellipse evaluates");
    let polar = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &polar,
        std::f64::consts::FRAC_PI_2,
    )
    .expect("polar curve evaluates");
    let polar_nurbs = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &polar_nurbs,
        0.5,
    )
    .expect("polar NURBS evaluates");
    assert!((circle.u - 2.0).abs() < 1.0e-12 && (circle.v + 1.0).abs() < 1.0e-12);
    assert!((circle_tangent.u + 4.0).abs() < 1.0e-12 && circle_tangent.v.abs() < 1.0e-12);
    assert!(ellipse.u.abs() < 1.0e-12 && (ellipse.v - 3.0).abs() < 1.0e-12);
    assert!((polar.u - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert!((polar.v - 3.0).abs() < 1.0e-12);
    assert!((polar_nurbs.u - std::f64::consts::FRAC_PI_4).abs() < 1.0e-12);
    assert!((polar_nurbs.v - 4.0).abs() < 1.0e-12);
}

#[test]
fn hyperbola_pcurve_keeps_its_point_when_only_the_tangent_overflows() {
    let hyperbola = PcurveGeometry::Hyperbola(
        crate::geometry::pcurve::HyperbolaPcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            1.0,
            f64::MAX,
        )
        .unwrap(),
    );
    let point = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &hyperbola,
        1.0e-7,
    )
    .unwrap();
    assert!((point.u - 1.0).abs() < 1.0e-12);
    assert!(point.v.is_finite() && point.v > 1.0e300);
    assert!(matches!(
        pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &hyperbola,
            1.0e-7
        ),
        Err(EvaluationFailure::NonFinite(_))
    ));
}

#[test]
fn hyperbolic_pcurve_keeps_its_point_when_only_the_tangent_overflows() {
    let hyperbolic = PcurveGeometry::Hyperbolic(
        crate::geometry::pcurve::HyperbolicPcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, f64::MAX),
        )
        .unwrap(),
    );
    let point = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &hyperbolic,
        1.0e-7,
    )
    .unwrap();
    assert!((point.u - 1.0).abs() < 1.0e-12);
    assert!(point.v.is_finite() && point.v > 1.0e300);
    assert!(matches!(
        pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &hyperbolic,
            1.0e-7
        ),
        Err(EvaluationFailure::NonFinite(_))
    ));
}

#[test]
fn spherical_great_circle_pcurve_preserves_affine_source_parameterization() {
    let geometry = PcurveGeometry::SphericalGreatCircle(
        crate::geometry::pcurve::SphericalGreatCirclePcurve::try_new(0.25, 0.5, 1.0, -0.75)
            .unwrap(),
    );
    let point = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &geometry,
        1.5,
    )
    .expect("great-circle pcurve evaluates");
    assert_eq!(point.u, 1.0);
    assert_eq!(point.v, (-0.75_f64).portable_atan());
}

#[test]
fn general_harmonic_pcurves_evaluate_their_vector_coefficients() {
    let harmonic = PcurveGeometry::Harmonic(
        crate::geometry::pcurve::HarmonicPcurve::try_new(
            Point2::new(2.0, 3.0),
            Point2::new(4.0, -1.0),
            Point2::new(2.0, 5.0),
        )
        .unwrap(),
    );
    let hyperbolic = PcurveGeometry::Hyperbolic(
        crate::geometry::pcurve::HyperbolicPcurve::try_new(
            Point2::new(-3.0, 7.0),
            Point2::new(2.5, -4.0),
            Point2::new(1.5, 0.75),
        )
        .unwrap(),
    );
    let angle = std::f64::consts::FRAC_PI_3;
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &harmonic,
            angle
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(
            2.0 + 4.0 * angle.portable_cos() + 2.0 * angle.portable_sin(),
            3.0 - angle.portable_cos() + 5.0 * angle.portable_sin(),
        ))
    );
    let parameter = 0.75_f64;
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &hyperbolic,
            parameter
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(
            -3.0 + 2.5 * parameter.portable_cosh() + 1.5 * parameter.portable_sinh(),
            7.0 - 4.0 * parameter.portable_cosh() + 0.75 * parameter.portable_sinh(),
        ))
    );
}

#[test]
fn transformed_pcurves_apply_the_map_to_all_differential_orders() {
    crate::eval::test_support::with_policy(cadmpeg_core::decode::DecodePolicy::service(), |ctx| {
        let geometry = PcurveGeometry::Transformed(
            crate::geometry::pcurve::PlacedPcurve::try_new(
                Box::new(PcurveGeometry::Parabola(
                    crate::geometry::pcurve::ParabolaPcurve::try_new(
                        Point2::new(1.0, 2.0),
                        Point2::new(1.0, 0.0),
                        Point2::new(0.0, 1.0),
                        0.5,
                    )
                    .unwrap(),
                )),
                Transform2::affine([[0.0, -2.0, 10.0], [2.0, 0.0, 20.0]])
                    .expect("affine transform"),
            )
            .expect("placed pcurve"),
        );

        assert_eq!(
            crate::eval::decode::pcurve_uv(
                crate::eval::admission::EvaluationAdmission::Standard,
                &geometry,
                2.0
            )
            .map(crate::units::FinitePoint2::get),
            Ok(Point2::new(2.0, 26.0))
        );
        assert_eq!(
            pcurve_tangent(
                crate::eval::admission::EvaluationAdmission::Standard,
                &geometry,
                2.0
            )
            .map(crate::units::FinitePoint2::get),
            Ok(Point2::new(-2.0, 4.0))
        );
        let differential = pcurve_uv_differential(
            &super::super::decode::Scratch::new(ctx),
            &geometry,
            crate::scalar::FiniteReal::TWO,
            crate::eval::PcurveOrder::Differential,
        )
        .expect("transformed pcurve differential");
        assert_eq!(
            differential
                .acceleration
                .map(crate::units::FinitePoint2::get),
            Some(Point2::new(0.0, 2.0))
        );
    });
}

#[test]
fn signed_offset_pcurves_use_the_exact_left_normal() {
    let line = PcurveGeometry::Offset(
        crate::geometry::pcurve::OffsetPcurve::try_new(
            2.0,
            Box::new(PcurveGeometry::Line(
                crate::geometry::pcurve::LinePcurve::try_new(
                    Point2::new(1.0, 2.0),
                    Point2::new(3.0, 4.0),
                )
                .unwrap(),
            )),
        )
        .unwrap(),
    );
    let circle = PcurveGeometry::Offset(
        crate::geometry::pcurve::OffsetPcurve::try_new(
            1.0,
            Box::new(PcurveGeometry::Circle(
                crate::geometry::pcurve::CirclePcurve::try_new(
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                    Point2::new(0.0, 1.0),
                    4.0,
                )
                .unwrap(),
            )),
        )
        .unwrap(),
    );
    let point = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &line,
        0.5,
    )
    .expect("regular line offset evaluates");
    assert!((point.u - 0.9).abs() < 1.0e-12);
    assert!((point.v - 5.2).abs() < 1.0e-12);
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &circle,
            0.0
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(3.0, 0.0))
    );
    assert_eq!(
        pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &line,
            0.5
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(3.0, 4.0))
    );
    assert_eq!(
        pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &circle,
            0.0
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(0.0, 3.0))
    );

    let rational_arc = PcurveGeometry::Offset(
        crate::geometry::pcurve::OffsetPcurve::try_new(
            0.25,
            Box::new(PcurveGeometry::Nurbs {
                nurbs: crate::geometry::pcurve::PcurveNurbs::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    vec![
                        Point2::new(1.0, 0.0),
                        Point2::new(1.0, 1.0),
                        Point2::new(0.0, 1.0),
                    ],
                    Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
                    false,
                )
                .unwrap(),
            }),
        )
        .unwrap(),
    );
    for parameter in [0.0, 0.5, 1.0] {
        let point = crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &rational_arc,
            parameter,
        )
        .expect("regular rational NURBS offset evaluates");
        let tangent = pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &rational_arc,
            parameter,
        )
        .expect("rational offset tangent");
        assert!((point.u.hypot(point.v) - 0.75).abs() < 1.0e-12);
        assert!((point.u * tangent.u + point.v * tangent.v).abs() < 1.0e-12);
    }

    let nested = PcurveGeometry::Offset(
        crate::geometry::pcurve::OffsetPcurve::try_new(1.0, Box::new(line)).unwrap(),
    );
    let nested_point = crate::eval::decode::pcurve_uv(
        crate::eval::admission::EvaluationAdmission::Standard,
        &nested,
        0.5,
    )
    .expect("nested offset point");
    assert!((nested_point.u - 0.1).abs() < 1.0e-12);
    assert!((nested_point.v - 5.8).abs() < 1.0e-12);
    assert_eq!(
        pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &nested,
            0.5
        ),
        Err(crate::eval::EvaluationFailure::NoValue)
    );
}

#[test]
fn evaluation_extrapolates_past_a_declared_domain_for_every_carrier() {
    // Degree 1 over two poles on [0, 1]: the knot interval is the declared
    // domain and the curve is the segment (0, 0) to (1, 2).
    let nurbs = PcurveGeometry::Nurbs {
        nurbs: crate::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 2.0)],
            None,
            false,
        )
        .unwrap(),
    };
    let trimmed = PcurveGeometry::Trimmed(
        crate::geometry::pcurve::TrimmedPcurve::try_new(
            [0.25, 0.75],
            true,
            Box::new(nurbs.clone()),
        )
        .unwrap(),
    );

    // The bare NURBS extrapolates its end span on both sides of the knot
    // interval, so out-of-domain is not a refusal anywhere in this evaluator.
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &nurbs,
            0.5
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(0.5, 1.0))
    );
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &nurbs,
            2.0
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(2.0, 4.0))
    );
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &nurbs,
            -1.0
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(-1.0, -2.0))
    );
    assert_eq!(
        pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &nurbs,
            2.0
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(1.0, 2.0))
    );

    // The trim declares [0.25, 0.75] and reparameterizes nothing, so it
    // answers exactly what its basis answers at every parameter, inside the
    // interval and outside it.
    for parameter in [-1.0, 0.1, 0.25, 0.5, 0.75, 2.0] {
        assert_eq!(
            crate::eval::decode::pcurve_uv(
                crate::eval::admission::EvaluationAdmission::Standard,
                &trimmed,
                parameter
            ),
            crate::eval::decode::pcurve_uv(
                crate::eval::admission::EvaluationAdmission::Standard,
                &nurbs,
                parameter
            )
        );
        assert_eq!(
            pcurve_tangent(
                crate::eval::admission::EvaluationAdmission::Standard,
                &trimmed,
                parameter
            ),
            pcurve_tangent(
                crate::eval::admission::EvaluationAdmission::Standard,
                &nurbs,
                parameter
            )
        );
    }
}

#[test]
fn an_offset_pcurve_whose_point_overflows_reports_the_non_finite_point() {
    let offset = |distance: f64| {
        PcurveGeometry::Offset(
            crate::geometry::pcurve::OffsetPcurve::try_new(
                distance,
                Box::new(PcurveGeometry::Line(
                    crate::geometry::pcurve::LinePcurve::try_new(
                        Point2::new(f64::MAX, 0.0),
                        Point2::new(0.0, 1.0),
                    )
                    .unwrap(),
                )),
            )
            .unwrap(),
        )
    };
    // The left normal of the upward line is -u, so a negative distance moves
    // the finite basis point past the largest finite u.
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &offset(-f64::MAX),
            0.0
        ),
        Err(crate::eval::EvaluationFailure::NonFinite(Point2::new(
            f64::INFINITY,
            0.0
        )))
    );
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &offset(f64::MAX),
            0.0
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(0.0, 0.0))
    );
    assert_eq!(
        pcurve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &offset(f64::MAX),
            0.0
        )
        .map(crate::units::FinitePoint2::get),
        Ok(Point2::new(0.0, 1.0))
    );
}

#[test]
fn pcurve_tangent_returns_the_session_depth_refusal() {
    use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: crate::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(0.5, 0.0),
                Point2::new(1.0, 0.0),
            ],
            Some(vec![1.0, 1.0, 1.0]),
            false,
        )
        .expect("rational line"),
    };
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    crate::eval::test_support::with_policy(policy, |ctx| {
        let Err(EvaluationFailure::ResourceLimit(original)) = pcurve_tangent(ctx, &pcurve, 0.5)
        else {
            panic!("tangent must return the depth refusal")
        };
        assert_eq!(original.dimension, ResourceDimension::RecursionDepth);
        assert_eq!((original.limit, original.used), (0, 0));
        assert_eq!(ctx.resource_refusal(), Some(original));
        assert_eq!(
            pcurve_tangent(ctx, &pcurve, f64::NAN),
            Err(EvaluationFailure::ResourceLimit(original))
        );
    });
}

#[test]
fn deeply_nested_pcurves_evaluate_on_a_small_stack_and_keep_the_depth_limit() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            use crate::eval::admission::EvaluationAdmission::Standard;
            use crate::geometry::pcurve::{LinePcurve, OffsetPcurve, PlacedPcurve, TrimmedPcurve};
            use crate::geometry::MAX_GEOMETRY_NESTING;

            let mut pcurve = PcurveGeometry::Line(LinePcurve::U_AXIS);
            let translate = Transform2::affine([[1.0, 0.0, 0.5], [0.0, 1.0, 0.0]]).unwrap();
            for _ in 0..MAX_GEOMETRY_NESTING - 1 {
                pcurve = PcurveGeometry::Transformed(
                    PlacedPcurve::try_new(Box::new(pcurve), translate).unwrap(),
                );
            }
            assert_eq!(
                crate::eval::decode::pcurve_uv(Standard, &pcurve, 0.5)
                    .unwrap()
                    .get(),
                Point2::new(128.0, 0.0)
            );
            assert_eq!(
                pcurve_tangent(Standard, &pcurve, 0.5).unwrap().get(),
                Point2::new(1.0, 0.0)
            );
            pcurve = PcurveGeometry::Transformed(
                PlacedPcurve::try_new(Box::new(pcurve), translate).unwrap(),
            );
            assert!(matches!(
                crate::eval::decode::pcurve_uv(Standard, &pcurve, 0.5),
                Err(EvaluationFailure::ResourceLimit(limit))
                    if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
                        && limit.limit == 256
            ));

            let mut mixed = PcurveGeometry::Line(LinePcurve::U_AXIS);
            for index in 0..MAX_GEOMETRY_NESTING - 1 {
                mixed = match index % 3 {
                    0 => PcurveGeometry::Trimmed(
                        TrimmedPcurve::try_new([0.0, 1.0], true, Box::new(mixed)).unwrap(),
                    ),
                    1 => PcurveGeometry::Transformed(
                        PlacedPcurve::try_new(Box::new(mixed), Transform2::identity()).unwrap(),
                    ),
                    _ => {
                        PcurveGeometry::Offset(OffsetPcurve::try_new(1.0, Box::new(mixed)).unwrap())
                    }
                };
            }
            assert!(matches!(
                crate::eval::decode::pcurve_uv(Standard, &mixed, 0.5),
                Err(EvaluationFailure::NoValue)
            ));
            mixed = PcurveGeometry::Offset(OffsetPcurve::try_new(1.0, Box::new(mixed)).unwrap());
            assert!(matches!(
                crate::eval::decode::pcurve_uv(Standard, &mixed, 0.5),
                Err(EvaluationFailure::ResourceLimit(limit))
                    if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
                        && limit.limit == 256
            ));
        })
        .unwrap()
        .join()
        .unwrap();
}

/// A NURBS pcurve reached through trims, evaluated for its point alone under
/// an admission without a work slice, states the point, failure and refusal
/// that its full evaluation states.
#[test]
fn a_nurbs_pcurve_point_alone_is_the_full_evaluations_point() {
    use crate::eval::admission::EvaluationAdmission;
    use crate::geometry::pcurve::{PcurveNurbs, TrimmedPcurve};
    use crate::units::FinitePoint2;
    use cadmpeg_core::decode::DecodePolicy;

    let nurbs = |degree, knots: Vec<f64>, points: Vec<Point2>, weights: Option<Vec<f64>>| {
        PcurveNurbs::from_lanes(degree, knots, points, weights, false)
            .ok()
            .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
    };
    let half = f64::MAX * 0.5;
    let bases = [
        nurbs(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(0.3, 1.0),
                Point2::new(0.6, -1.0),
                Point2::new(0.9, 2.0),
                Point2::new(1.0, 0.0),
            ],
            None,
        ),
        nurbs(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(1.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(0.0, 1.0),
            ],
            Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
        ),
        // Finite points whose derivatives leave the finite range.
        nurbs(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(half, 0.0),
                Point2::new(-half, half),
                Point2::new(half, -half),
            ],
            None,
        ),
        // Points that leave the finite range.
        nurbs(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                Point2::new(f64::MAX, f64::MAX),
                Point2::new(f64::MAX, -f64::MAX),
            ],
            Some(vec![1.0, 1e-300]),
        ),
    ];
    let trimmed = |basis: PcurveGeometry| {
        PcurveGeometry::Trimmed(TrimmedPcurve::try_new([0.0, 1.0], true, Box::new(basis)).unwrap())
    };
    let carriers: Vec<_> = bases
        .into_iter()
        .flatten()
        .flat_map(|basis| {
            [
                basis.clone(),
                trimmed(basis.clone()),
                trimmed(trimmed(basis)),
            ]
        })
        .collect();
    assert_eq!(carriers.len(), 12);
    let full = |admission: EvaluationAdmission<'_, '_>, geometry: &PcurveGeometry, t: f64| {
        let scratch = super::super::decode::Scratch::new(admission);
        let result = crate::scalar::FiniteReal::new(t)
            .ok_or(EvaluationFailure::NoValue)
            .and_then(|t| {
                let evaluated = pcurve_uv_differential(
                    &scratch,
                    geometry,
                    t,
                    crate::eval::PcurveOrder::Differential,
                )
                .ok_or(EvaluationFailure::NoValue)?;
                if let Some(refusal) = evaluated.refusal {
                    return Err(refusal.into());
                }
                evaluated.point.map_err(EvaluationFailure::NonFinite)
            });
        scratch.settle(result)
    };
    let bits = |result: Result<FinitePoint2, EvaluationFailure<Point2>>| match result {
        Ok(point) => format!(
            "ok {:x} {:x}",
            point.get().u.to_bits(),
            point.get().v.to_bits()
        ),
        Err(EvaluationFailure::NonFinite(point)) => {
            format!("reached {:x} {:x}", point.u.to_bits(), point.v.to_bits())
        }
        Err(failure) => format!("{failure:?}"),
    };
    let depths = [None, Some(0), Some(1), Some(2)];
    for geometry in &carriers {
        for t in [-1.0, 0.0, 0.1, 0.5, 0.9, 1.0, 2.0, 1e300, f64::NAN] {
            assert_eq!(
                bits(crate::eval::decode::pcurve_uv(
                    EvaluationAdmission::Standard,
                    geometry,
                    t
                )),
                bits(full(EvaluationAdmission::Standard, geometry, t)),
                "{geometry:?} at {t}"
            );
            for depth in depths {
                let mut policy = DecodePolicy::service();
                if let Some(depth) = depth {
                    policy.limits.max_recursion_depth = depth;
                }
                let evaluate = |point_only: bool| {
                    crate::eval::test_support::with_policy(policy, |ctx| {
                        let admissions = [
                            EvaluationAdmission::Decode(ctx),
                            EvaluationAdmission::Write(ctx),
                        ];
                        admissions.map(|admission| {
                            let result = if point_only {
                                crate::eval::decode::pcurve_uv(admission, geometry, t)
                            } else {
                                full(admission, geometry, t)
                            };
                            (bits(result), ctx.resource_refusal())
                        })
                    })
                };
                assert_eq!(
                    evaluate(true),
                    evaluate(false),
                    "{geometry:?} at {t}, depth {depth:?}"
                );
            }
        }
    }
}

/// The fused point and tangent are those of the separate evaluations under
/// every admission and work slice, and they charge one evaluation.
#[test]
fn a_fused_point_and_tangent_are_the_separate_evaluations() {
    use crate::eval::admission::EvaluationAdmission;
    use crate::eval::pcurve_point_and_tangent;
    use crate::geometry::pcurve::{OffsetPcurve, PcurveNurbs, PlacedPcurve, TrimmedPcurve};
    use crate::units::FinitePoint2;
    use cadmpeg_core::decode::WorkBudget;

    let nurbs = |degree, knots: Vec<f64>, points: Vec<Point2>, weights: Option<Vec<f64>>| {
        PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(degree, knots, points, weights, false).unwrap(),
        }
    };
    let half = f64::MAX * 0.5;
    let bases = [
        nurbs(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(0.3, 1.0),
                Point2::new(0.6, -1.0),
                Point2::new(0.9, 2.0),
                Point2::new(1.0, 0.0),
            ],
            None,
        ),
        nurbs(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(1.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(0.0, 1.0),
            ],
            Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
        ),
        // Finite points whose derivatives leave the finite range.
        nurbs(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(half, 0.0),
                Point2::new(-half, half),
                Point2::new(half, -half),
            ],
            None,
        ),
        PcurveGeometry::Hyperbola(
            crate::geometry::pcurve::HyperbolaPcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                1.0,
                f64::MAX,
            )
            .unwrap(),
        ),
    ];
    let carriers: Vec<_> = bases
        .into_iter()
        .flat_map(|basis| {
            [
                basis.clone(),
                PcurveGeometry::Trimmed(
                    TrimmedPcurve::try_new([0.0, 1.0], true, Box::new(basis.clone())).unwrap(),
                ),
                PcurveGeometry::Transformed(
                    PlacedPcurve::try_new(
                        Box::new(basis.clone()),
                        Transform2::affine([[0.0, -2.0, 10.0], [2.0, 0.0, 20.0]]).unwrap(),
                    )
                    .unwrap(),
                ),
                PcurveGeometry::Offset(OffsetPcurve::try_new(0.25, Box::new(basis)).unwrap()),
            ]
        })
        .collect();
    let bits = |result: Result<FinitePoint2, EvaluationFailure<Point2>>| match result {
        Ok(point) => format!(
            "ok {:x} {:x}",
            point.get().u.to_bits(),
            point.get().v.to_bits()
        ),
        Err(EvaluationFailure::NonFinite(point)) => {
            format!("reached {:x} {:x}", point.u.to_bits(), point.v.to_bits())
        }
        Err(failure) => format!("{failure:?}"),
    };
    let fused = |admission: EvaluationAdmission<'_, '_>, geometry: &PcurveGeometry, t: f64| {
        let both = pcurve_point_and_tangent(admission, geometry, t);
        [bits(both.point), bits(both.tangent)]
    };
    let separate = |admission: EvaluationAdmission<'_, '_>, geometry: &PcurveGeometry, t: f64| {
        [
            bits(crate::eval::decode::pcurve_uv(admission, geometry, t)),
            bits(pcurve_tangent(admission, geometry, t)),
        ]
    };
    for geometry in &carriers {
        for t in [-1.0, 0.0, 1.0e-7, 0.1, 0.5, 0.9, 1.0, 2.0, 1e300, f64::NAN] {
            let case = format!("{geometry:?} at {t}");
            assert_eq!(
                fused(EvaluationAdmission::Standard, geometry, t),
                separate(EvaluationAdmission::Standard, geometry, t),
                "{case}"
            );
            // An evaluation under a fresh slice of `budget` steps, with the
            // steps it charged.
            let sliced =
                |budget: usize, run: &dyn Fn(EvaluationAdmission<'_, '_>) -> [String; 2]| {
                    crate::eval::test_support::with_policy(
                        cadmpeg_core::decode::DecodePolicy::service(),
                        |ctx| {
                            let parent = WorkBudget::new(budget);
                            let answer = EvaluationAdmission::Decode(ctx)
                                .within_work_slice(&parent, |admission| {
                                    Ok::<_, EvaluationFailure<()>>(run(admission))
                                })
                                .map_err(|failure| format!("{failure:?}"));
                            (answer, parent.consumed())
                        },
                    )
                };
            let point_alone = |admission: EvaluationAdmission<'_, '_>| {
                [
                    bits(crate::eval::decode::pcurve_uv(admission, geometry, t)),
                    String::new(),
                ]
            };
            let tangent_alone = |admission: EvaluationAdmission<'_, '_>| {
                [String::new(), bits(pcurve_tangent(admission, geometry, t))]
            };
            let (_, charged) = sliced(1 << 40, &tangent_alone);
            for budget in (0..=charged + 1).chain([1 << 40]) {
                let (together, together_charged) =
                    sliced(budget, &|admission| fused(admission, geometry, t));
                let (point, _) = sliced(budget, &point_alone);
                let (tangent, tangent_charged) = sliced(budget, &tangent_alone);
                let expected =
                    point.and_then(|[point, _]| tangent.map(|[_, tangent]| [point, tangent]));
                assert_eq!(together, expected, "{case}, budget {budget}");
                assert_eq!(together_charged, tangent_charged, "{case}, budget {budget}");
            }
        }
    }
}
