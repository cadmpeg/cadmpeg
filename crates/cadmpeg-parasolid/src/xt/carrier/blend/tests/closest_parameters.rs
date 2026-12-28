// SPDX-License-Identifier: Apache-2.0
//! Decode-owner unit tests.

use crate::xt::carrier::blend::{
    bernstein_product, closest_nurbs_curve_parameter_with_budget, closest_pcurve_parameters,
    homogeneous_residual_distance, real_polynomial_roots,
};
use cadmpeg_ir::geometry::nurbs::{bezier::homogeneous_spans, NurbsCurve};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::math::{Point2, Point3};

const CLOSE_BRANCH_WEIGHTS: [f64; 5] = [1.0, 1.1, 0.9, 1.2, 1.0];
const CLOSE_BRANCH_NUMERATORS: [f64; 5] = [
    0.006_306_3,
    -0.029_213_45,
    0.095_295_133_333_333_34,
    -0.070_192_95,
    0.024_297_3,
];

fn close_branch_pcurve() -> PcurveGeometry {
    let controls = CLOSE_BRANCH_NUMERATORS
        .into_iter()
        .zip(CLOSE_BRANCH_WEIGHTS)
        .map(|(numerator, weight)| Point2::new(numerator / weight, 0.0))
        .collect();
    PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            4,
            vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            controls,
            Some(CLOSE_BRANCH_WEIGHTS.to_vec()),
            false,
        )
        .unwrap(),
    }
}

#[test]
fn rational_pcurve_incidence_isolates_close_branches() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let pcurve = close_branch_pcurve();
        let roots =
            closest_pcurve_parameters(geometry_ctx, &pcurve, Point2::new(0.0, 0.0), Some(0.11))
                .expect("evaluation stays within session limits")
                .expect("complete homogeneous root isolation");

        assert_eq!(roots.len(), 4);
        for (actual, expected) in roots.iter().zip([0.1001, 0.1, 0.7, 0.9]) {
            assert!((actual - expected).abs() < 1.0e-8);
        }
    });
}

#[test]
fn rational_pcurve_closest_search_retains_close_global_branches() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let pcurve = close_branch_pcurve();
        let parameters =
            closest_pcurve_parameters(geometry_ctx, &pcurve, Point2::new(0.0, 1.0e-4), Some(0.11))
                .expect("evaluation stays within session limits")
                .expect("complete global closest-point search");

        assert_eq!(parameters.len(), 4, "{parameters:?}");
        for (actual, expected) in parameters.iter().zip([0.1001, 0.1, 0.7, 0.9]) {
            assert!((actual - expected).abs() < 1.0e-8);
        }
    });
}

#[test]
fn rational_spine_closest_search_resolves_close_global_branches() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let control_points = CLOSE_BRANCH_NUMERATORS
            .into_iter()
            .zip(CLOSE_BRANCH_WEIGHTS)
            .map(|(numerator, weight)| Point3::new(numerator / weight, 0.0, 0.0))
            .collect::<Vec<_>>();
        let curve = NurbsCurve::from_lanes(
            4,
            vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            control_points,
            Some(CLOSE_BRANCH_WEIGHTS.to_vec()),
            false,
        )
        .unwrap();
        let point = Point3::new(0.0, 1.0e-4, 0.0);

        let first = closest_nurbs_curve_parameter_with_budget(
            &curve,
            point,
            Some(0.099),
            &crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                8_000_000,
            ),
        )
        .expect("first close branch");
        let second = closest_nurbs_curve_parameter_with_budget(
            &curve,
            point,
            Some(0.101),
            &crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                8_000_000,
            ),
        )
        .expect("second close branch");
        let remote = closest_nurbs_curve_parameter_with_budget(
            &curve,
            point,
            Some(0.69),
            &crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                8_000_000,
            ),
        )
        .expect("remote global branch");

        assert!((first - 0.1).abs() < 1.0e-8);
        assert!((second - 0.1001).abs() < 1.0e-8);
        assert!((remote - 0.7).abs() < 1.0e-8);
    });
}

#[test]
fn periodic_nurbs_inversion_lifts_the_continuation_phase() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let knots = vec![0.0, 0.0, 1.0, 2.0, 2.0];
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                knots.clone(),
                vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                    Point2::new(0.0, 0.0),
                ],
                None,
                true,
            )
            .unwrap(),
        };
        let curve = NurbsCurve::from_lanes(
            1,
            knots,
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
            ],
            None,
            true,
        )
        .unwrap();

        assert_eq!(
            closest_pcurve_parameters(geometry_ctx, &pcurve, Point2::new(0.0, 0.0), Some(4.1))
                .expect("evaluation stays within session limits")
                .expect("periodic pcurve phase"),
            [4.0]
        );
        assert_eq!(
            closest_nurbs_curve_parameter_with_budget(
                &curve,
                Point3::new(0.0, 0.0, 0.0),
                Some(4.1),
                &crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                    geometry_ctx,
                    8_000_000
                )
            )
            .expect("periodic curve phase"),
            4.0
        );
    });
}

#[test]
fn polynomial_root_isolation_retains_repeated_real_roots() {
    let roots = real_polynomial_roots(&[-1.0, 3.5, -3.0, -0.5, 1.0]).expect("finite quartic roots");

    assert_eq!(roots.len(), 3);
    for (actual, expected) in roots.iter().zip([-2.0, 0.5, 1.0]) {
        assert!((actual - expected).abs() < 1.0e-10, "{actual}");
    }

    let linear = real_polynomial_roots(&[-0.5, 1.0]).expect("linear");
    assert_eq!(linear.len(), 1);
    assert!((linear[0] - 0.5).abs() < 1.0e-12, "{linear:?}");
    assert!(real_polynomial_roots(&[3.0]).expect("constant").is_empty());

    // x^32 * (x + 2) * (x - 4) * (x + 1/2) * (x - 1/4). Thirty-seven
    // coefficients spill the 34-value stack. The roots outside [-1, 1] come
    // back as reciprocals of the reversed polynomial, and the root at 0 stays.
    let mut wide = Vec::new();
    for _ in 0..32 {
        wide.push(0.0);
    }
    wide.extend([1.0, -1.75, -8.625, -1.75, 1.0]);
    let wide_roots = real_polynomial_roots(&wide).expect("wide");
    for expected in [-2.0, -0.5, 0.0, 0.25, 4.0] {
        assert!(
            wide_roots
                .iter()
                .any(|root| (root - expected).abs() < 1.0e-8),
            "{wide_roots:?} missing {expected}"
        );
    }
}

#[test]
fn coincident_pcurve_interval_retains_seed_and_boundaries() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                [Point2::new(2.0, -3.0); 3].to_vec(),
                None,
                false,
            )
            .unwrap(),
        };
        let roots =
            closest_pcurve_parameters(geometry_ctx, &pcurve, Point2::new(2.0, -3.0), Some(0.3))
                .expect("evaluation stays within session limits")
                .expect("coincident interval");

        assert_eq!(roots, [0.3, 0.0, 1.0]);
    });
}

#[test]
fn pcurve_bezier_extraction_preserves_rational_knot_spans() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let knots = [0.0, 0.0, 0.0, 0.25, 0.75, 1.0, 1.0, 1.0];
        let points = [
            Point2::new(-1.0, 0.0),
            Point2::new(0.0, 2.0),
            Point2::new(1.0, -1.0),
            Point2::new(2.0, 3.0),
            Point2::new(4.0, 0.0),
        ];
        let weights = [1.0, 1.5, 0.75, 2.0, 1.25];
        let controls = points
            .iter()
            .zip(weights)
            .map(|(point, weight)| [point.u * weight, point.v * weight, weight])
            .collect::<Vec<_>>();
        let spans = homogeneous_spans(2, &knots, &controls).expect("valid Bézier extraction");

        assert_eq!(spans.len(), 3);
        for span in &spans {
            for fraction in [0.0, 0.5, 1.0] {
                let parameter = span.domain[0] + fraction * (span.domain[1] - span.domain[0]);
                let expected = cadmpeg_ir::eval::nurbs_pcurve_uv(
                    geometry_ctx,
                    2,
                    &knots,
                    &points,
                    Some(&weights),
                    parameter,
                )
                .expect("source NURBS evaluation");
                let actual = homogeneous_residual_distance(&span.controls, parameter, span.domain);
                let expected = expected.as_raw();
                assert!((actual - expected.u.hypot(expected.v)).abs() < 1.0e-12);
            }
        }
    });
}

#[test]
fn a_bernstein_product_is_bit_for_bit_the_sum_over_its_index_pairs() {
    let real = |index: usize| f64::from(u32::try_from(index).unwrap());
    let binomial = |n: usize, k: usize| {
        let k = k.min(n - k);
        (1..=k).fold(1.0, |value, index| {
            value * real(n - k + index) / real(index)
        })
    };
    let controls = |degree: usize, phase: f64| -> Vec<f64> {
        (0..=degree)
            .map(|index| (phase + 1.7 * real(index)).sin() / 3.0)
            .collect()
    };
    for first_degree in [0, 1, 2, 3, 5, 9, 40] {
        for second_degree in [0, 1, 2, 4, 7, 30] {
            let first = controls(first_degree, 0.3);
            let second = controls(second_degree, 1.1);
            let degree = first_degree + second_degree;
            let expected: Vec<u64> = (0..=degree)
                .map(|index| {
                    (index.saturating_sub(second_degree)..=index.min(first_degree))
                        .map(|at| {
                            first[at]
                                * second[index - at]
                                * binomial(first_degree, at)
                                * binomial(second_degree, index - at)
                                / binomial(degree, index)
                        })
                        .sum::<f64>()
                        .to_bits()
                })
                .collect();
            let product = bernstein_product(&first, &second).unwrap();
            let product: Vec<u64> = product.into_iter().map(f64::to_bits).collect();
            assert_eq!(product, expected, "{first_degree} {second_degree}");
        }
    }
}
