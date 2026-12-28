// SPDX-License-Identifier: Apache-2.0
use crate::scalar::FiniteReal;

#[test]
fn numerical_audit_parameter_reflection_preserves_shifted_endpoints() {
    let finite = |value: f64| FiniteReal::new(value).unwrap();
    for [start, end] in [
        [1.0e16, 1.0e16 + 2.0],
        [1.0e308, 1.1e308],
        [-f64::MAX, f64::MAX],
    ] {
        let [start, end] = [finite(start), finite(end)];
        assert_eq!(
            crate::scalar::reflect_parameter(start, start, end),
            Some(end)
        );
        assert_eq!(
            crate::scalar::reflect_parameter(end, start, end),
            Some(start)
        );
    }
    assert_eq!(
        crate::scalar::reflect_parameter(finite(0.0), finite(-f64::MAX), finite(f64::MAX))
            .map(FiniteReal::get),
        Some(0.0)
    );
    assert!(
        crate::scalar::reflect_parameter(finite(-f64::MAX), finite(0.0), finite(f64::MAX))
            .is_none()
    );
}

#[test]
fn reflected_knots_include_exterior_knots_and_canonical_zero() {
    let knots = [1e16 - 2.0, 1e16, 1e16 + 2.0, 1e16 + 4.0];
    assert_eq!(
        crate::scalar::reflected_knots(&knots, [1e16, 1e16 + 2.0]),
        knots
    );
    for knots in [[-0.0, 1.0], [0.0, 1.0]] {
        let reflected = crate::scalar::reflected_knots(&knots, [0.0, 1.0]);
        assert_eq!(reflected[0].to_bits(), 0.0_f64.to_bits());
    }
    assert_eq!(
        crate::scalar::reflected_knots(&[0.1, 0.3], [0.1, 0.3]),
        [0.1, 0.3]
    );
    assert!(crate::scalar::reflected_knots(&[f64::NAN], [0.0, 1.0])[0].is_nan());
}

#[test]
fn numerical_audit_product_quotient_preserves_representable_results() {
    let finite = |value: f64| FiniteReal::new(value).unwrap();
    assert_eq!(
        crate::scalar::multiply_divide(finite(0.0), finite(1.0e200), finite(1.0e-200))
            .map(FiniteReal::get),
        Some(0.0)
    );
    for value in [f64::from_bits(1), 1.0e-200, 1.0, 1.0e200, f64::MAX] {
        let result = crate::scalar::multiply_divide(finite(value), finite(value), finite(value))
            .unwrap()
            .get();
        assert!((result / value - 1.0).abs() <= 4.0 * f64::EPSILON);
    }
    assert!(
        crate::scalar::multiply_divide(FiniteReal::ONE, FiniteReal::ONE, FiniteReal::ZERO)
            .is_none()
    );
}

#[test]
fn numerical_ranges_products_keep_intermediate_exponents() {
    use crate::scalar::{product_quotient, scaled_sinh_cosh};
    assert_eq!(
        product_quotient([1e200, 1e200], [4.0, 1e200]).map(FiniteReal::get),
        Some(2.5e199)
    );
    assert_eq!(
        product_quotient([2.0, 1e308, 0.5], []).map(FiniteReal::get),
        Some(1e308)
    );
    assert_eq!(product_quotient([1.0], [0.0]), None);
    assert_eq!(product_quotient([f64::NAN], [1.0]), None);
    assert_eq!(product_quotient([f64::MAX, 2.0], []), None);
    for parameter in [-720.0_f64, 720.0] {
        let expected = (parameter.abs() + 1e-10_f64.ln()).exp() * 0.5;
        let (sinh, cosh) = scaled_sinh_cosh(
            FiniteReal::new(1e-10).unwrap(),
            FiniteReal::new(parameter).unwrap(),
        )
        .unwrap();
        let (sinh, cosh) = (sinh.get(), cosh.get());
        assert!((cosh / expected - 1.0).abs() < 1024.0 * f64::EPSILON);
        assert_eq!(sinh, parameter.signum() * cosh);
    }
    assert_eq!(
        scaled_sinh_cosh(FiniteReal::ZERO, FiniteReal::new(2000.0).unwrap())
            .ok()
            .map(|(sinh, cosh)| (sinh.get(), cosh.get())),
        Some((0.0, 0.0))
    );
    assert_eq!(
        scaled_sinh_cosh(FiniteReal::ONE, FiniteReal::new(2000.0).unwrap()).ok(),
        None
    );
    assert_eq!(
        scaled_sinh_cosh(FiniteReal::new(2.0).unwrap(), FiniteReal::ZERO)
            .ok()
            .map(|(sinh, cosh)| (sinh.get(), cosh.get())),
        Some((0.0, 2.0))
    );
}

#[test]
fn numerical_ranges_interpolation_and_wrapping_avoid_endpoint_subtraction_overflow() {
    use crate::scalar::{interpolate, wrap_parameter};
    assert_eq!(
        interpolate(-1e308, 1e308, 0.5).map(FiniteReal::get),
        Some(0.0)
    );
    assert_eq!(
        interpolate(-1e308, 1e308, 0.0).map(FiniteReal::get),
        Some(-1e308)
    );
    assert_eq!(
        interpolate(-1e308, 1e308, 1.0).map(FiniteReal::get),
        Some(1e308)
    );
    assert_eq!(interpolate(0.0, 1.0, f64::NAN), None);
    assert_eq!(
        wrap_parameter(1e308, -1e308, 0.0).map(FiniteReal::get),
        Some(-1e308)
    );
    assert_eq!(
        wrap_parameter(1.5e308, -1e308, 1e308).map(FiniteReal::get),
        Some(-5e307)
    );
    assert_eq!(
        wrap_parameter(1.0, -1.0, 1.0).map(FiniteReal::get),
        Some(-1.0)
    );
    assert_eq!(
        wrap_parameter(0.5, -1.0, 1.0).map(FiniteReal::get),
        Some(0.5)
    );
    assert_eq!(wrap_parameter(1.0, 0.0, 0.0), None);
}

#[test]
fn a_power_of_two_bound_normalises_without_moving_a_significand() {
    use crate::scalar::{power_of_two_bound, scale_power_of_two};
    for value in [
        f64::from_bits(1),
        -1.0e-200,
        0.5,
        1.0,
        -6.0,
        1.0e200,
        f64::MAX,
    ] {
        let exponent = power_of_two_bound(value).unwrap();
        let normalised = scale_power_of_two(value, -exponent).unwrap().get();
        assert!((0.5..1.0).contains(&normalised.abs()));
        assert_eq!(
            scale_power_of_two(normalised, exponent).map(FiniteReal::get),
            Some(value)
        );
    }
    assert_eq!(power_of_two_bound(1.0), Some(1));
    assert_eq!(power_of_two_bound(-6.0), Some(3));
    for value in [0.0, -0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(power_of_two_bound(value), None);
    }
}

#[test]
fn audit_regression_power_scaling_preserves_extreme_finite_results() {
    use crate::scalar::scale_power_of_two;
    let minimum = f64::from_bits(1);
    let maximum_power = 2.0_f64.powi(1023);
    assert_eq!(
        scale_power_of_two(minimum, 2097).map(FiniteReal::get),
        Some(maximum_power)
    );
    assert_eq!(
        scale_power_of_two(maximum_power, -2097).map(FiniteReal::get),
        Some(minimum)
    );
    assert_eq!(
        scale_power_of_two(1.5, -1074).map(FiniteReal::get),
        Some(2.0 * minimum)
    );
    assert_eq!(scale_power_of_two(1.0, i32::MAX), None);
    assert_eq!(
        scale_power_of_two(1.0, i32::MIN).map(FiniteReal::get),
        Some(0.0)
    );
    assert_eq!(
        scale_power_of_two(-0.0, i32::MAX).unwrap().get().to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(scale_power_of_two(f64::NAN, 0), None);
}

#[test]
fn numerical_0922b_parameter_fraction_preserves_finite_charts() {
    for (parameter, start, end, expected) in [
        (0.0, -1e308, 1e308, 0.5),
        (-1e308, -1e308, 1e308, 0.0),
        (1e308, -1e308, 1e308, 1.0),
        (-2.0, 0.0, 1.0, -2.0),
        (3.0, 0.0, 1.0, 3.0),
    ] {
        assert_eq!(
            crate::scalar::parameter_fraction(parameter, start, end).map(FiniteReal::get),
            Some(expected)
        );
    }
}

#[test]
fn numerical_audit_domains_do_not_admit_disjoint_parameter_ranges() {
    for domain in [[0.0_f64, 1.], [0., 1e-16], [-1e308, 1e308]] {
        for value in [domain[0], domain[0].midpoint(domain[1]), domain[1]] {
            assert!(crate::scalar::parameter_in_domain(
                value,
                domain,
                64. * f64::EPSILON
            ));
        }
    }
    for d in [1., 1e-16] {
        assert!(!crate::scalar::parameter_in_domain(
            2. * d,
            [0., d],
            64. * f64::EPSILON
        ));
        assert!(!crate::scalar::parameter_in_domain(
            -d,
            [0., d],
            64. * f64::EPSILON
        ));
        assert!(crate::scalar::parameter_in_domain(
            d.next_up(),
            [0., d],
            64. * f64::EPSILON
        ));
    }
    assert!(!crate::scalar::parameter_in_domain(f64::NAN, [0., 1.], 0.));
}

#[test]
fn scaled_hyperbolic_products_that_overflow_carry_their_plain_products() {
    use crate::scalar::scaled_sinh_cosh;
    let (sinh, cosh) = scaled_sinh_cosh(FiniteReal::new(f64::MAX).unwrap(), FiniteReal::ONE)
        .expect_err("the products overflow");
    assert_eq!((sinh, cosh), (f64::INFINITY, f64::INFINITY));
    assert_eq!(
        scaled_sinh_cosh(FiniteReal::ONE.negated(), FiniteReal::new(-2000.0).unwrap()),
        Err((f64::INFINITY, f64::NEG_INFINITY))
    );
}
