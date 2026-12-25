use cadmpeg_core::serde_erase::json;

#[cfg(target_pointer_width = "64")]
#[test]
fn finite_real_index_refuses_an_inexact_f64_value() {
    assert!(super::FiniteReal::from_index(9_007_199_254_740_993).is_none());
}

#[test]
fn subnormal_units_refuses_an_inexact_f64_count() {
    assert!(super::FiniteReal::subnormal_units(false, 9_007_199_254_740_993).is_none());
}

#[test]
fn nonzero_angle_magnitude_carries_positive_admission() {
    use crate::scalar::NonZeroAngle;

    for source in [0.25, -0.25, f64::MIN_POSITIVE, -f64::MIN_POSITIVE] {
        let angle = NonZeroAngle::new(source).unwrap();
        assert_eq!(angle.abs().get().to_bits(), source.abs().to_bits());
    }
    assert!(NonZeroAngle::new(0.0).is_none());
}

#[test]
fn feature_scalars_reject_nonfinite_constructor_and_serde_values() {
    use crate::scalar::{Angle, Length};
    use serde::de::value::{Error, F64Deserializer};

    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(Length::new(value).is_none());
        assert!(Angle::new(value).is_none());
        assert!(
            <Length as serde::Deserialize>::deserialize(F64Deserializer::<Error>::new(value))
                .is_err()
        );
        assert!(
            <Angle as serde::Deserialize>::deserialize(F64Deserializer::<Error>::new(value))
                .is_err()
        );
    }
    for value in [-10.0, 0.0, 10.0] {
        let length = Length::new(value).unwrap();
        let angle = Angle::new(value).unwrap();
        assert_eq!(length.get(), value);
        assert_eq!(angle.get(), value);
        assert_eq!(json::to_value(length).unwrap(), cadmpeg_core::json!(value));
        assert_eq!(json::to_value(angle).unwrap(), cadmpeg_core::json!(value));
        assert_eq!(
            json::from_value::<Length>(cadmpeg_core::json!(value)).unwrap(),
            length
        );
        assert_eq!(
            json::from_value::<Angle>(cadmpeg_core::json!(value)).unwrap(),
            angle
        );
    }
}

#[test]
fn positive_lengths_reject_zero_negative_and_nonfinite_values() {
    use crate::scalar::PositiveLength;
    use serde::de::value::{Error, F64Deserializer};

    for value in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(PositiveLength::new(value).is_none());
        assert!(<PositiveLength as serde::Deserialize>::deserialize(
            F64Deserializer::<Error>::new(value)
        )
        .is_err());
    }
    let length = PositiveLength::new(2.5).unwrap();
    assert_eq!(length.get(), 2.5);
    assert_eq!(json::to_value(length).unwrap(), cadmpeg_core::json!(2.5));
    assert_eq!(
        serde_json::from_str::<PositiveLength>("2.5").unwrap(),
        length
    );
}

#[test]
fn positive_i64_admits_the_full_positive_signed_lane() {
    use crate::scalar::PositiveI64;

    for value in [0_i64, -1] {
        assert!(PositiveI64::new(value).is_none());
        assert!(json::from_value::<PositiveI64>(cadmpeg_core::json!(value)).is_err());
    }
    assert!(json::from_value::<PositiveI64>(cadmpeg_core::json!(1.5)).is_err());

    let maximum = PositiveI64::new(i64::MAX).unwrap();
    assert_eq!(maximum.get(), i64::MAX);
    assert_eq!(
        json::to_value(maximum).unwrap(),
        cadmpeg_core::json!(i64::MAX)
    );
    assert_eq!(
        json::from_value::<PositiveI64>(cadmpeg_core::json!(i64::MAX)).unwrap(),
        maximum
    );
}

#[test]
fn bounded_feature_scalars_reject_out_of_domain_values_on_every_admission_route() {
    use crate::scalar::{
        FiniteReal, Fraction, InteriorAngle, NonNegativeLength, NonZeroLength, NonZeroReal,
        PositiveAngle, PositiveReal, SlopeAngle,
    };
    use serde::de::value::{Error, F64Deserializer};
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    macro_rules! check {
        ($ty:ty, valid: [$($valid:expr),*], invalid: [$($invalid:expr),*]) => {
            for value in [$($valid),*] {
                let admitted = <$ty>::new(value).unwrap();
                assert_eq!(admitted.get().to_bits(), value.to_bits());
                let wire = cadmpeg_core::serde_erase::json::to_string(&admitted).unwrap();
                let decoded: $ty = serde_json::from_str(&wire).unwrap();
                assert_eq!(decoded.get().to_bits(), (value + 0.0).to_bits());
            }
            for value in [$($invalid,)* f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                assert!(<$ty>::new(value).is_none());
                assert!(<$ty as serde::Deserialize>::deserialize(F64Deserializer::<Error>::new(value)).is_err());
            }
        };
    }

    check!(NonNegativeLength, valid: [-0.0, 0.0, 2.0], invalid: [-1.0]);
    check!(SlopeAngle, valid: [-1.0, -0.0, 0.0, 1.0], invalid: [-FRAC_PI_2, FRAC_PI_2, PI]);
    check!(InteriorAngle, valid: [0.5, FRAC_PI_2], invalid: [-1.0, 0.0, PI]);
    check!(PositiveAngle, valid: [1.0, TAU, 2.0 * TAU], invalid: [-1.0, -0.0, 0.0]);
    check!(FiniteReal, valid: [-10.0, -0.0, 0.0, 10.0], invalid: []);
    check!(PositiveReal, valid: [0.5, 10.0], invalid: [-1.0, -0.0, 0.0]);
    check!(NonZeroLength, valid: [-2.0, 0.5], invalid: [-0.0, 0.0]);
    check!(NonZeroReal, valid: [-2.0, 0.5], invalid: [-0.0, 0.0]);
    check!(Fraction, valid: [-0.0, 0.0, 0.5, 1.0], invalid: [-0.5, 1.5]);
}

#[test]
fn every_subset_edge_widens_without_a_check_and_restricts_through_admission() {
    use crate::scalar::{
        Angle, FiniteReal, Fraction, InteriorAngle, Length, NonNegativeLength, NonNegativeReal,
        NonZeroAngle, NonZeroLength, NonZeroReal, PositiveAngle, PositiveLength, PositiveReal,
        SlopeAngle,
    };

    // Each row is one subset edge: the source domain, a value inside it, and a
    // value the destination accepts that the source refuses.
    macro_rules! edge {
        ($from:ty => $to:ty, inside: $inside:expr, outside: $outside:expr) => {{
            let inside: f64 = $inside;
            let outside: f64 = $outside;
            let source = <$from>::new(inside).expect("an inside value");
            let widened: $to = <$to>::from(source);
            assert_eq!(widened.get().to_bits(), inside.to_bits());
            let restricted = <$from>::try_from(widened).expect("the value stays inside");
            assert_eq!(restricted.get().to_bits(), inside.to_bits());
            let refused = <$to>::new(outside).expect("an outside value the destination accepts");
            assert!(<$from>::try_from(refused).is_err());
            1_usize
        }};
    }

    let edges = edge!(PositiveLength => NonZeroLength, inside: 2.0, outside: -2.0)
        + edge!(PositiveLength => NonNegativeLength, inside: 2.0, outside: 0.0)
        + edge!(PositiveLength => Length, inside: 2.0, outside: -2.0)
        + edge!(NonZeroLength => Length, inside: -2.0, outside: 0.0)
        + edge!(NonNegativeLength => Length, inside: 0.0, outside: -2.0)
        + edge!(InteriorAngle => PositiveAngle, inside: 1.0, outside: 4.0)
        + edge!(InteriorAngle => NonZeroAngle, inside: 1.0, outside: -1.0)
        + edge!(InteriorAngle => Angle, inside: 1.0, outside: 0.0)
        + edge!(PositiveAngle => NonZeroAngle, inside: 1.0, outside: -1.0)
        + edge!(PositiveAngle => Angle, inside: 1.0, outside: -1.0)
        + edge!(NonZeroAngle => Angle, inside: -1.0, outside: 0.0)
        + edge!(SlopeAngle => Angle, inside: 1.0, outside: 3.0)
        + edge!(PositiveReal => NonZeroReal, inside: 2.0, outside: -2.0)
        + edge!(PositiveReal => NonNegativeReal, inside: 2.0, outside: 0.0)
        + edge!(PositiveReal => FiniteReal, inside: 2.0, outside: -2.0)
        + edge!(NonZeroReal => FiniteReal, inside: -2.0, outside: 0.0)
        + edge!(NonNegativeReal => FiniteReal, inside: 0.0, outside: -2.0)
        + edge!(Fraction => NonNegativeReal, inside: 0.5, outside: 2.0)
        + edge!(Fraction => FiniteReal, inside: 0.5, outside: -0.5);
    assert_eq!(edges, 19);
}

#[test]
fn finite_scalar_magnitudes_stay_admitted() {
    use crate::scalar::{Angle, FiniteReal, Length};

    for value in [
        -0.0,
        0.0,
        -2.5,
        3.0,
        f64::MIN,
        f64::MAX,
        -f64::MIN_POSITIVE,
        -f64::from_bits(1),
    ] {
        let magnitude = value.abs().to_bits();
        let length = Length::new(value).expect("a finite length").abs();
        let angle = Angle::new(value).expect("a finite angle").abs();
        let real = FiniteReal::new(value).expect("a finite real").abs();
        assert_eq!(length.get().to_bits(), magnitude);
        assert_eq!(angle.get().to_bits(), magnitude);
        assert_eq!(real.get().to_bits(), magnitude);
        assert_eq!(Length::new(length.get()), Some(length));
        assert_eq!(Angle::new(angle.get()), Some(angle));
        assert_eq!(FiniteReal::new(real.get()), Some(real));
    }
}

#[test]
fn an_assigned_real_keeps_its_bits_in_the_length_and_angle_families() {
    use crate::scalar::{Angle, FiniteReal, Length};

    for value in [-0.0, 0.0, -2.5, 3.0, f64::MIN, f64::MAX, -f64::from_bits(1)] {
        let real = FiniteReal::new(value).expect("a finite real");
        let length = Length::from_assigned_real(real);
        let angle = Angle::from_assigned_real(real);
        assert_eq!(length.get().to_bits(), value.to_bits());
        assert_eq!(angle.get().to_bits(), value.to_bits());
        assert_eq!(Length::new(value), Some(length));
        assert_eq!(Angle::new(value), Some(angle));
    }
}

#[test]
fn wide_intervals_have_finite_affine_coefficients() {
    use crate::topology::IncreasingParameterInterval;

    let wide = IncreasingParameterInterval::new([-f64::MAX, f64::MAX]).unwrap();
    let unit = IncreasingParameterInterval::new([0.0, 1.0]).unwrap();
    let (scale, offset) = wide.affine_coefficients_to(unit).unwrap();
    assert!((scale.get() * f64::MAX - 0.5).abs() < 8.0 * f64::EPSILON);
    assert!((offset.get() - 0.5).abs() < 8.0 * f64::EPSILON);
    assert_eq!(
        wide.affine_coefficients_to(wide),
        Some((super::FiniteReal::ONE, super::FiniteReal::ZERO))
    );
}

#[test]
fn finite_lanes_optional_bounds_and_arrays_admit_all_or_nothing() {
    use super::FiniteReal;

    let lanes = FiniteReal::lanes([vec![1.0, -2.0], vec![]]).unwrap();
    assert_eq!(FiniteReal::raw_lanes(&lanes), [vec![1.0, -2.0], vec![]]);
    assert!(FiniteReal::lanes([vec![1.0], vec![f64::NAN]]).is_none());
    assert_eq!(
        FiniteReal::optional([Some(3.0), None]),
        Some([FiniteReal::new(3.0), None])
    );
    assert!(FiniteReal::optional([None, Some(f64::INFINITY)]).is_none());
    assert_eq!(
        FiniteReal::array([4.0, 5.0]),
        Some([FiniteReal::new(4.0).unwrap(), FiniteReal::new(5.0).unwrap()])
    );
    assert!(FiniteReal::array([4.0, f64::NEG_INFINITY]).is_none());
}

#[test]
fn an_interval_projects_a_value_onto_its_nearest_point() {
    use crate::scalar::{ExtendedReal, FiniteReal};
    use crate::topology::ParameterInterval;

    let interval = ParameterInterval::new([-1.0, 2.0]).unwrap();
    let project = |value| interval.project(ExtendedReal::new(value).unwrap()).get();
    assert_eq!(project(0.5), 0.5);
    assert_eq!(project(-3.0), -1.0);
    assert_eq!(project(5.0), 2.0);
    assert_eq!(project(f64::INFINITY), 2.0);
    assert_eq!(project(f64::NEG_INFINITY), -1.0);
    assert!(ExtendedReal::new(f64::NAN).is_none());

    // A step past the finite range projects onto the nearer endpoint.
    let far = FiniteReal::new(-f64::MAX).unwrap();
    let step = FiniteReal::new(f64::MAX).unwrap();
    assert_eq!(
        interval
            .project(ExtendedReal::stepped(far, FiniteReal::ONE, step))
            .get(),
        -1.0
    );
    assert_eq!(
        interval
            .project(ExtendedReal::stepped(step, FiniteReal::ONE, far))
            .get(),
        2.0
    );
    assert_eq!(
        interval
            .project(ExtendedReal::stepped(
                FiniteReal::ONE,
                FiniteReal::new(0.5).unwrap(),
                FiniteReal::ONE
            ))
            .get(),
        0.5
    );
}

#[test]
fn finite_reals_halve_average_and_count_without_a_check() {
    use crate::scalar::FiniteReal;
    use crate::units::FiniteVector;

    let max = FiniteReal::new(f64::MAX).unwrap();
    assert_eq!(max.midpoint(max).get(), f64::MAX);
    assert_eq!(max.midpoint(max.negated()).get(), 0.0);
    assert_eq!(max.halved().get(), f64::MAX / 2.0);
    assert_eq!(
        FiniteReal::from_index(7)
            .expect("small index is exactly representable")
            .get(),
        7.0
    );
    assert_eq!(
        FiniteVector::<2>::new([1.5, -2.0])
            .unwrap()
            .finite_components()
            .map(FiniteReal::get),
        [1.5, -2.0]
    );
}

#[test]
fn a_magnification_is_a_finite_scale_of_at_least_one() {
    use crate::scalar::{Magnification, PositiveReal};

    for value in [0.5, 0.0, -2.0, f64::NAN, f64::INFINITY] {
        assert!(Magnification::new(value).is_none());
    }
    let one = Magnification::new(1.0).expect("one is a magnification");
    assert_eq!(PositiveReal::from(one).get(), 1.0);
    assert_eq!(Magnification::MILLIMETERS_PER_METER.get(), 1000.0);
    let half = PositiveReal::new(0.5).expect("a positive fixture");
    assert!(Magnification::try_from(half).is_err());
}

/// A positive scale keeps a nonnegative value nonnegative, a signed zero
/// included; only a product that overflows is refused.
#[test]
fn scaled_nonnegative_values_are_refused_only_on_overflow() {
    use crate::scalar::{NonNegativeLength, NonNegativeReal, PositiveReal};

    let tiny = PositiveReal::new(1.0e-300).expect("a positive scale");
    let huge = PositiveReal::new(f64::MAX).expect("a positive scale");
    for value in [-0.0, 0.0, 5.0e-324] {
        let length = NonNegativeLength::new(value).expect("a nonnegative fixture");
        let scaled = length
            .scaled(tiny)
            .expect("a product that does not overflow");
        assert_eq!(scaled.get().to_bits(), (value * 1.0e-300).to_bits());
        let real = NonNegativeReal::new(value).expect("a nonnegative fixture");
        assert_eq!(
            real.scaled(tiny).map(|scaled| scaled.get().to_bits()),
            Some((value * 1.0e-300).to_bits())
        );
    }
    let two = NonNegativeLength::new(2.0).expect("a nonnegative fixture");
    assert!(two.scaled(huge).is_none());
    assert!(NonNegativeReal::new(2.0)
        .expect("a nonnegative fixture")
        .scaled(huge)
        .is_none());
}

/// A factor of at least one cannot round a nonzero length to zero, the
/// smallest subnormal included; only a product that overflows is refused.
#[test]
fn a_magnified_nonzero_length_is_refused_only_on_overflow() {
    use crate::scalar::{Magnification, NonZeroLength};

    let factor = Magnification::MILLIMETERS_PER_METER;
    for value in [5.0e-324, -5.0e-324, 0.003, -0.003] {
        let length = NonZeroLength::new(value).expect("a nonzero fixture");
        let magnified = length.magnified(factor).expect("a nonzero finite product");
        assert_eq!(magnified.get(), value * 1000.0);
    }
    let one = Magnification::new(1.0).expect("one is a magnification");
    let smallest = NonZeroLength::new(5.0e-324).expect("a nonzero fixture");
    assert_eq!(smallest.magnified(one), Some(smallest));
    let large = NonZeroLength::new(-f64::MAX).expect("a nonzero fixture");
    assert!(large.magnified(factor).is_none());
}

/// The first of two ordered values is admitted positive and finite, the
/// second only positive; both can round to one value.
#[test]
fn an_ordered_pair_scales_and_refuses_the_first_failing_value() {
    use crate::scalar::{PositiveLength, PositiveReal};

    let scale = |value: f64| PositiveReal::new(value).expect("a positive scale");
    let minor = 1.9_f64;
    let major = f64::from_bits(minor.to_bits() + 1);
    let pair = PositiveLength::scale_ordered_pair([major, minor], scale(25.4))
        .expect("the pair keeps its order");
    assert_eq!(pair.map(PositiveLength::get), [48.26, 48.26]);
    assert_eq!(
        PositiveLength::scale_ordered_pair([f64::MAX, 1.0], scale(2.0)),
        Err(0)
    );
    assert_eq!(
        PositiveLength::scale_ordered_pair([1.0e-320, 1.0e-320], scale(1.0e-10)),
        Err(0)
    );
    assert_eq!(
        PositiveLength::scale_ordered_pair([1.0, 1.0e-320], scale(1.0e-10)),
        Err(1)
    );
    assert_eq!(
        PositiveLength::scale_ordered_pair([1.0, f64::NEG_INFINITY], scale(2.0)),
        Err(1)
    );
}

#[test]
fn a_vector_charts_by_the_binade_of_its_largest_component() {
    use crate::math::Vector3;
    use crate::units::FiniteVector3;

    // 4 lies in [2^2, 2^3), so the chart divides by 8.
    let ([x, y, z], exponent) = FiniteVector3::new(Vector3::new(3.0, -4.0, 0.5))
        .expect("finite vector")
        .binade_chart()
        .expect("a nonzero vector has a chart");
    assert_eq!(exponent, 3);
    assert_eq!([x.get(), y.get(), z.get()], [0.375, -0.5, 0.0625]);
    // The largest finite magnitude charts into [0.5, 1).
    let ([x, _, _], exponent) = FiniteVector3::new(Vector3::new(f64::MAX, 0.0, 0.0))
        .expect("finite vector")
        .binade_chart()
        .expect("a nonzero vector has a chart");
    assert_eq!(exponent, 1024);
    assert!((0.5..1.0).contains(&x.get()));
    assert!(FiniteVector3::ZERO.binade_chart().is_none());
}

#[test]
fn a_unit_component_below_the_normal_range_is_one_quotient_of_its_component() {
    use crate::math::Vector3;
    use crate::units::FiniteVector3;

    // The chart halves (1, 1e-320, 0): 1e-320 charts below the normal range,
    // so its unit component is 1e-320 over the chart's norm 1/2, times 1/2,
    // rounded once: 1e-320 itself.
    let tiny = 1.0e-320;
    let unit = FiniteVector3::new(Vector3::new(1.0, tiny, 0.0))
        .expect("finite vector")
        .unit_nonzero()
        .expect("a nonzero vector has a direction");
    assert_eq!(unit.x, 1.0);
    assert_eq!(unit.y.to_bits(), tiny.to_bits());
    assert_eq!(unit.z, 0.0);
}

#[test]
fn admitted_scalar_narrowing_keeps_raw_constructor_values_and_signs() {
    use crate::scalar::{FiniteReal, NonZeroLength, PositiveReal};

    for value in [f64::MIN_POSITIVE, 1.0, f64::MAX] {
        let finite = FiniteReal::new(value).unwrap();
        assert_eq!(PositiveReal::from_finite(finite), PositiveReal::new(value));
        assert_eq!(
            NonZeroLength::from_assigned_real(finite),
            NonZeroLength::new(value)
        );
    }
    for value in [-f64::MAX, -f64::MIN_POSITIVE, -0.0, 0.0] {
        let finite = FiniteReal::new(value).unwrap();
        assert_eq!(PositiveReal::from_finite(finite), PositiveReal::new(value));
        assert_eq!(
            NonZeroLength::from_assigned_real(finite),
            NonZeroLength::new(value)
        );
    }
}

#[test]
fn finite_binary32_preserves_source_precision_and_rejects_nonfinite_values() {
    use crate::scalar::FiniteBinary32;
    use serde::de::value::{Error, F32Deserializer};

    for source in [0.1_f32, -0.0_f32, f32::MIN_POSITIVE] {
        let value = FiniteBinary32::new(source).unwrap();
        assert_eq!(value.get().to_bits(), source.to_bits());
        assert_eq!(
            json::to_string(&value).unwrap(),
            json::to_string(&(source + 0.0)).unwrap()
        );
    }
    for source in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(FiniteBinary32::new(source).is_none());
        assert!(<FiniteBinary32 as serde::Deserialize>::deserialize(
            F32Deserializer::<Error>::new(source)
        )
        .is_err());
    }
}

#[test]
fn a_byte_is_the_nearest_channel_value() {
    use crate::topology::Color;

    let stored = Color::from_rgba8(1, 128, 254, 255);
    assert_eq!(stored.to_rgba8(), [1, 128, 254, 255]);
    assert!(stored.is_rgb8());
    let between = Color::new(0.5, 0.0, 1.0, 0.3).unwrap();
    assert_eq!(between.to_rgba8(), [128, 0, 255, 77]);
    assert!(!between.is_rgb8());
}
