// SPDX-License-Identifier: Apache-2.0
use crate::math::{Point3, Vector3};
use crate::scalar::{FiniteReal, FiniteVector3};

/// Values that reach every case of a cross product component: zeros of
/// both signs, exact cancellation, subnormal and huge products, and
/// non-finite components.
const CROSS_COMPONENTS: [f64; 14] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    3.0,
    0.1,
    1.0 + f64::EPSILON,
    1.0e-160,
    -2.5e-170,
    1.0e160,
    -3.0e200,
    f64::MIN_POSITIVE,
    f64::INFINITY,
    f64::NAN,
];

const EPS_UNIT_RESULT: f64 = 8.0 * f64::EPSILON;

#[test]
fn numerical_audit_dot_retains_finite_cancellation() {
    assert_eq!(
        Vector3::new(1e308, 1e308, 0.0).dot(Vector3::new(2.0, -2.0, 0.0)),
        0.0
    );
}

#[test]
fn numerical_audit_cross_of_parallel_large_vectors_is_zero() {
    let vector = Vector3::new(1e200, 1e200, 1e200);
    assert_eq!(vector.cross(vector), Vector3::new(0.0, 0.0, 0.0));
}

#[test]
fn numerical_audit_unit_preserves_representable_subnormal_component() {
    let tiny = f64::from_bits(1);
    let vector = Vector3::new(1.0, tiny, 0.0);
    assert_eq!(
        FiniteVector3::new(vector)
            .and_then(FiniteVector3::unit_nonzero)
            .unwrap()
            .y
            .to_bits(),
        tiny.to_bits()
    );
    assert_eq!(vector.unit().unwrap().y.to_bits(), tiny.to_bits());
}

#[test]
fn unit_vector_preserves_finite_direction_without_squared_length_overflow() {
    for scale in [1.0, 2.0_f64.powi(600), f64::MAX] {
        for (input, expected) in [
            (Vector3::new(scale, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
            (Vector3::new(0.0, -scale, 0.0), Vector3::new(0.0, -1.0, 0.0)),
            (Vector3::new(0.0, 0.0, scale), Vector3::new(0.0, 0.0, 1.0)),
            (
                Vector3::new(scale, -scale, scale),
                Vector3::new(1.0, -1.0, 1.0).scale(1.0 / 3.0_f64.sqrt()),
            ),
        ] {
            let actual = input.unit().expect("finite nondegenerate direction");
            assert!((actual.x - expected.x).abs() <= EPS_UNIT_RESULT);
            assert!((actual.y - expected.y).abs() <= EPS_UNIT_RESULT);
            assert!((actual.z - expected.z).abs() <= EPS_UNIT_RESULT);
            assert!((actual.norm() - 1.0).abs() <= EPS_UNIT_RESULT);
        }
    }
}

#[test]
fn unit_vector_preserves_the_epsilon_degeneracy_boundary() {
    for x in [0.0, f64::from_bits(1), f64::MIN_POSITIVE, f64::EPSILON] {
        assert!(Vector3::new(x, 0.0, 0.0).unit().is_none());
        assert!(Vector3::new(0.0, -x, 0.0).unit().is_none());
    }
    let above = f64::from_bits(f64::EPSILON.to_bits() + 1);
    assert_eq!(
        Vector3::new(above, 0.0, 0.0).unit(),
        Some(Vector3::new(1.0, 0.0, 0.0))
    );
    let diagonal = Vector3::new(f64::EPSILON, f64::EPSILON, 0.0)
        .unit()
        .unwrap();
    assert!((diagonal.x - 1.0 / 2.0_f64.sqrt()).abs() <= EPS_UNIT_RESULT);
    assert!((diagonal.y - diagonal.x).abs() <= EPS_UNIT_RESULT);
    assert_eq!(diagonal.z, 0.0);
}

#[test]
fn unit_vector_refuses_each_nonfinite_component() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for input in [
            Vector3::new(value, 1.0, 1.0),
            Vector3::new(1.0, value, 1.0),
            Vector3::new(1.0, 1.0, value),
        ] {
            assert!(input.unit().is_none());
        }
    }
}

#[test]
fn numerical_audit_lengths_and_nonzero_directions_keep_the_finite_range() {
    for magnitude in [f64::from_bits(1), 1.0e-200, 1.0, 1.0e200, f64::MAX] {
        let vector = Vector3::new(magnitude, 0.0, 0.0);
        assert_eq!(vector.norm(), magnitude);
        assert_eq!(
            Point3::new(magnitude, 0.0, 0.0).distance(Point3::new(0.0, 0.0, 0.0)),
            magnitude
        );
        assert_eq!(
            FiniteVector3::new(vector).and_then(FiniteVector3::unit_nonzero),
            Some(Vector3::new(1.0, 0.0, 0.0))
        );
    }
    let diagonal = FiniteVector3::new(Vector3::new(f64::MAX, f64::MAX, 0.0))
        .and_then(FiniteVector3::unit_nonzero)
        .unwrap();
    assert!((diagonal.norm() - 1.0).abs() <= EPS_UNIT_RESULT);
    assert!(FiniteVector3::ZERO.unit_nonzero().is_none());
    assert!(FiniteVector3::new(Vector3::new(f64::INFINITY, 0.0, 0.0))
        .and_then(FiniteVector3::unit_nonzero)
        .is_none());
}

fn any_unit_component() -> impl proptest::strategy::Strategy<Value = f64> {
    use proptest::strategy::Strategy;
    proptest::prop_oneof![
        3 => proptest::num::u64::ANY.prop_map(f64::from_bits),
        2 => (proptest::bool::ANY, 0.0..4.0_f64)
            .prop_map(|(negative, scale)| if negative { -scale } else { scale } * f64::EPSILON),
        1 => proptest::sample::select(vec![
            0.0,
            -0.0,
            f64::EPSILON,
            2.0 * f64::EPSILON,
            f64::from_bits((2.0 * f64::EPSILON).to_bits() + 1),
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            1.0,
            f64::MAX,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ]),
    ]
}

proptest::proptest! {
    #[test]
    fn a_unit_vector_is_none_at_the_length_threshold_and_else_the_nonzero_unit(
        [x, y, z] in [any_unit_component(), any_unit_component(), any_unit_component()],
    ) {
        let vector = Vector3::new(x, y, z);
        let expected = if vector.norm() <= f64::EPSILON {
            None
        } else {
            FiniteVector3::new(vector).and_then(FiniteVector3::unit_nonzero)
        };
        let bits = |unit: Option<Vector3>| unit.map(|unit| [unit.x, unit.y, unit.z].map(f64::to_bits));
        proptest::prop_assert_eq!(bits(vector.unit()), bits(expected));
    }
}

fn vector_bits(vector: Vector3) -> [u64; 3] {
    [vector.x, vector.y, vector.z].map(f64::to_bits)
}

fn cross_by_components(left: Vector3, right: Vector3) -> Vector3 {
    let component = |a: f64, b: f64, c: f64, d: f64| {
        crate::scalar::sum::finite_dot([a, -b], [c, d]).map_or_else(|plain| plain, FiniteReal::get)
    };
    Vector3::new(
        component(left.y, left.z, right.z, right.y),
        component(left.z, left.x, right.x, right.z),
        component(left.x, left.y, right.y, right.x),
    )
}

proptest::proptest! {
    #[test]
    fn a_cross_and_dot_product_state_the_bits_of_their_finite_dot_products(
        [x, y, z] in [any_unit_component(), any_unit_component(), any_unit_component()],
        other in [any_unit_component(), any_unit_component(), any_unit_component()],
        units in [-2_i64..=2, -2_i64..=2, -2_i64..=2],
        near in proptest::bool::ANY,
    ) {
        let left = Vector3::new(x, y, z);
        let other: [f64; 3] = if near {
            std::array::from_fn(|index| {
                f64::from_bits([x, y, z][index].to_bits().wrapping_add_signed(units[index]))
            })
        } else {
            other
        };
        let right = Vector3::new(other[0], other[1], other[2]);
        proptest::prop_assert_eq!(
            vector_bits(left.cross(right)),
            vector_bits(cross_by_components(left, right))
        );
        proptest::prop_assert_eq!(
            left.dot(right).to_bits(),
            crate::scalar::sum::finite_dot([x, y, z], other)
                .map_or_else(|plain| plain, FiniteReal::get)
                .to_bits()
        );
    }
}

#[test]
fn cross_has_the_bits_of_the_plain_dot_components() {
    let component = |a: f64, b: f64, c: f64, d: f64| {
        crate::scalar::sum::plain_dot([a, -b], [c, d]).map(|value| value.get().to_bits())
    };
    for &a in &CROSS_COMPONENTS {
        for &b in &CROSS_COMPONENTS {
            for &c in &CROSS_COMPONENTS {
                for &d in &CROSS_COMPONENTS {
                    assert_eq!(
                        super::plain_cross_component(a, b, c, d).map(f64::to_bits),
                        component(a, b, c, d),
                        "{a} {b} {c} {d}"
                    );
                }
            }
        }
    }
}

#[test]
fn vector3_cross_single_component_cancellation_bit_identical() {
    let reference = |a: Vector3, b: Vector3| {
        let comp = |p: f64, q: f64, r: f64, s: f64| {
            crate::scalar::sum::finite_dot([p, -q], [r, s])
                .map_or_else(|plain| plain, FiniteReal::get)
        };
        Vector3::new(
            comp(a.y, a.z, b.z, b.y),
            comp(a.z, a.x, b.x, b.z),
            comp(a.x, a.y, b.y, b.x),
        )
    };
    let cases = [
        (Vector3::new(1.0, 2.0, 0.0), Vector3::new(3.0, 6.0, 4.0)),
        (
            Vector3::new(1.0 + f64::EPSILON, 3.0, 5.0),
            Vector3::new(2.0 + 2.0 * f64::EPSILON, 6.0, 7.0),
        ),
        (
            Vector3::new(1.0e-160, 1.0, 2.0),
            Vector3::new(3.0, 1.0e-160, 4.0),
        ),
        (
            Vector3::new(0.0, -0.0, 1.0e160),
            Vector3::new(1.0e160, 1.0, -0.0),
        ),
        (
            Vector3::new(f64::INFINITY, 1.0, 2.0),
            Vector3::new(1.0, f64::NAN, 3.0),
        ),
    ];
    for (a, b) in cases {
        let actual = a.cross(b);
        let expected = reference(a, b);
        assert_eq!(
            [actual.x.to_bits(), actual.y.to_bits(), actual.z.to_bits()],
            [
                expected.x.to_bits(),
                expected.y.to_bits(),
                expected.z.to_bits(),
            ],
            "{a:?} x {b:?}"
        );
    }
}

#[test]
fn numerical_audit_squared_distance_accumulates_subnormal_squares() {
    let component = 2.0_f64.powi(-538);
    let point = Point3::new(component, component, component);
    assert_eq!(
        point.distance_squared(Point3::new(0.0, 0.0, 0.0)).to_bits(),
        1
    );
}
