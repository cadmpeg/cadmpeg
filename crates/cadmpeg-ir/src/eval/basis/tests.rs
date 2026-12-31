// SPDX-License-Identifier: Apache-2.0

use super::SpanBasis;
use crate::eval::test_support::with_policy;
use cadmpeg_core::decode::DecodePolicy;

#[test]
fn knot_span_refuses_oversized_degree_and_count_without_overflow() {
    let knots = [0.0, 1.0];
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert_eq!(
        crate::eval::basis::bspline_span(&ctx, &knots, usize::MAX, 1, 0.5).expect("shape check"),
        None
    );
    assert_eq!(
        crate::eval::basis::bspline_span(&ctx, &knots, usize::MAX - 1, usize::MAX, 0.5)
            .expect("shape check"),
        None
    );
}

#[test]
fn cubic_and_quartic_bases_match_bernstein_values() {
    let policy = DecodePolicy::service();
    with_policy(policy, |ctx| {
        let scratch = crate::eval::decode::Scratch::new(ctx);
        let cubic_knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let cubic = super::bspline_basis(&scratch, &cubic_knots, 3, 3, 0.5).unwrap();
        assert!(matches!(
            cubic,
            crate::eval::decode::SupportValues::Inline { .. }
        ));
        assert_eq!(&*cubic, &[0.125, 0.375, 0.375, 0.125]);
        assert_eq!(
            &*super::bspline_basis_derivative(&scratch, &cubic_knots, 3, 3, 0.5).unwrap(),
            &[-0.75, -0.75, 0.75, 0.75]
        );
        assert_eq!(
            &*super::bspline_basis_second_derivative(&scratch, &cubic_knots, 3, 3, 0.5).unwrap(),
            &[3.0, -3.0, -3.0, 3.0]
        );
        let higher_knots = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let quartic = super::bspline_basis(&scratch, &higher_knots, 4, 4, 0.5).unwrap();
        assert_eq!(&*quartic, &[0.0625, 0.25, 0.375, 0.25, 0.0625]);
        assert!(scratch.refused().is_none());
    });
}

#[test]
fn bases_partition_unity_and_unit_scaled_derivatives_match() {
    with_policy(DecodePolicy::service(), |ctx| {
        for degree in [0, 1, 2, 3, 4, 7, 15] {
            let mut knots = vec![0.0; degree + 1];
            knots.extend(vec![1.0; degree + 1]);
            let scratch = crate::eval::decode::Scratch::new(ctx);
            let basis = super::bspline_basis(&scratch, &knots, degree, degree, 0.5).unwrap();
            let first =
                super::bspline_basis_derivative(&scratch, &knots, degree, degree, 0.5).unwrap();
            let second =
                super::bspline_basis_second_derivative(&scratch, &knots, degree, degree, 0.5)
                    .unwrap();
            let scaled = super::bspline_basis_scaled_derivatives(
                &scratch,
                &knots,
                degree,
                degree,
                0.5,
                crate::scalar::PositiveReal::ONE,
            )
            .unwrap();
            assert!((basis.iter().sum::<f64>() - 1.0).abs() < f64::EPSILON * 64.0);
            assert!(first.iter().sum::<f64>().abs() < f64::EPSILON * 512.0);
            assert!(second.iter().sum::<f64>().abs() < f64::EPSILON * 4096.0);
            assert_eq!(&*scaled.first, &*first);
            assert_eq!(&*scaled.second, &*second);
            scratch.unless_refused().unwrap();
        }
    });
}

#[test]
fn a_span_basis_blends_the_rows_of_its_span() {
    let knots = [0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0];
    let rows = [[0.0, 1.0], [2.0, 0.0], [4.0, 1.0], [6.0, 0.0]];
    let at = |t| {
        SpanBasis::at(&knots, rows.len(), t)
            .expect("the knots support four rows")
            .blend(|row| rows.get(row).copied())
            .expect("four rows")
    };
    for (t, expected) in [
        (0.0, rows[0]),
        (1.0, [8.0 / 3.0, 1.0 / 3.0]),
        (3.0, rows[3]),
    ] {
        let point = at(t);
        assert!(
            (point[0] - expected[0]).abs() < 1.0e-14 && (point[1] - expected[1]).abs() < 1.0e-14,
            "{t}: {point:?}"
        );
    }
    let before = at(-1.0);
    let quadratic = |[a, b, c]: [f64; 3], t: f64| {
        a * (1.0 - t) * (1.0 - t) + b * 2.0 * t * (1.0 - t) + c * t * t
    };
    assert!((before[0] - quadratic([0.0, 2.0, 8.0 / 3.0], -1.0)).abs() < 1.0e-13);
    assert!((before[1] - quadratic([1.0, 0.0, 1.0 / 3.0], -1.0)).abs() < 1.0e-13);

    assert!(SpanBasis::at(&knots[..4], rows.len(), 0.5).is_none());
    let basis = SpanBasis::at(&knots, rows.len(), 2.0).expect("the knots support four rows");
    assert!(basis.blend(|row| rows[..3].get(row).copied()).is_none());
}

/// Rows at the knot averages of a cubic give the parameter itself.
#[test]
fn a_repeated_knot_at_the_end_of_an_unclamped_domain_keeps_the_curve() {
    let repeated_end = [-1.0, -1.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0];
    let repeated_start = [-2.0, -1.0, -1.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0];
    for knots in [repeated_end, repeated_start] {
        for t in [0.0, 0.5, 1.0] {
            let average = |row: usize| Some([knots[row + 1..=row + 3].iter().sum::<f64>() / 3.0]);
            let [value] = SpanBasis::at(&knots, 5, t).unwrap().blend(average).unwrap();
            assert!((value - t).abs() < 1e-12, "{value} at {t} of {knots:?}");
        }
    }
}

#[test]
fn de_boor_blend_checks_bounds_and_handles_weights_and_zero_spans() {
    let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let mut work = [[0.0, 0.0], [1.0, 2.0], [2.0, 1.0], [3.0, 0.0]];
    let mut weights = [1.0, 2.0, 1.0, 1.0];
    assert!(super::de_boor_blend(3, &knots[..5], 0, 0.25, &mut work, None, 0.0).is_none());
    assert!(super::de_boor_blend(3, &knots, 0, 0.25, &mut work[..3], None, 0.0).is_none());
    assert!(
        super::de_boor_blend(3, &knots, 0, 0.25, &mut work, Some(&mut weights[..3]), 0.0).is_none()
    );
    assert!(super::de_boor_blend(3, &knots, 0, 0.5, &mut work, Some(&mut weights), 0.0).is_some());
    assert_eq!(work[3], [1.5, 1.125]);
    assert_eq!(weights[3], 1.375);
    let mut zero_span = [[1.0], [2.0], [4.0]];
    let repeated = [0.0, 0.0, 0.0, 0.0, 1.0];
    assert!(super::de_boor_blend(2, &repeated, 0, 0.0, &mut zero_span, None, 0.0).is_some());
    assert_eq!(zero_span[2], [1.0]);
}

#[test]
fn fill_bspline_basis_with_partials_matches_cubic_bernstein_derivatives() {
    let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let (mut values, mut partials) = ([0.0; 4], [0.0; 4]);
    let span = super::fill_bspline_basis_with_partials::<true>(
        &knots,
        3,
        4,
        0.25,
        &mut values,
        &mut partials,
    )
    .expect("valid cubic span");
    assert_eq!(span, 3);
    let unit = super::ClampedBezierUnit::of(0.0, 1.0, 0.25).expect("unit");
    for (got, expected) in values.iter().zip(unit.degree_3_values()) {
        assert!((got - expected).abs() < 1e-12, "{got} vs {expected}");
    }
    for (got, expected) in partials.iter().zip(unit.degree_3_slopes()) {
        assert!((got - expected).abs() < 1e-12, "{got} vs {expected}");
    }
    let mut vals0 = [0.0; 1];
    let mut d0 = [0.0; 1];
    assert_eq!(
        super::fill_bspline_basis_with_partials::<true>(
            &[0.0, 1.0],
            0,
            1,
            0.5,
            &mut vals0,
            &mut d0
        ),
        Some(0)
    );
    assert_eq!((vals0[0], d0[0]), (1.0, 0.0));
}
