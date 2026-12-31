// SPDX-License-Identifier: Apache-2.0
//! Shared numerical operations for CATIA geometry.

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::planar::ellipse;
use cadmpeg_ir::scalar::UnitVector3;

pub(crate) fn circle_point(circle: &CircleCurve, angle: f64) -> Point3 {
    let radius = circle.radius().get();
    let [[x, y], _] = ellipse::offsets([radius, radius], angle);
    circle
        .center()
        .get()
        .translated(*circle.frame().reference().as_raw(), x)
        .translated(*circle.frame().binormal().as_raw(), y)
}

pub(crate) fn unit_vector<V>(value: V) -> Option<UnitVector3>
where
    V: Into<[f64; 3]>,
{
    UnitVector3::normalized_by_largest_component(Vector3::from(value.into()))
}

/// The bits of three components, which are the same for both signs of zero.
pub(crate) fn value_bits<V: Into<[f64; 3]>>(value: V) -> [u64; 3] {
    value.into().map(|component| (component + 0.0).to_bits())
}

pub(crate) fn distance<P: Into<[f64; 3]>>(left: P, right: P) -> f64 {
    let left = left.into();
    let right = right.into();
    (left[0] - right[0])
        .hypot(left[1] - right[1])
        .hypot(left[2] - right[2])
}

pub(crate) fn distance_at_most<P: Into<[f64; 3]>>(left: P, right: P, limit: f64) -> bool {
    let left = left.into();
    let right = right.into();
    left.iter()
        .zip(&right)
        .all(|(left, right)| (left - right).abs() <= limit)
        && distance(left, right) <= limit
}

/// Whether a stored active range is increasing and inside the knots of its curve.
pub(crate) fn range_in_knots(range: [f64; 2], knots: [f64; 2]) -> bool {
    const ENDPOINT_RELATIVE: f64 = 1.0e-9;
    let tolerance = ENDPOINT_RELATIVE * (1.0 + knots[0].abs().max(knots[1].abs()));
    tolerance.is_finite()
        && knots[0] < knots[1]
        && range[0] < range[1]
        && range[0] >= knots[0] - tolerance
        && range[1] <= knots[1] + tolerance
}

/// Whether a line in the parameters of a surface of revolution both turns and
/// climbs. A line that differs from a ruling or a circle by the rounding of its
/// stored parameters is no helix.
pub(crate) fn is_helical(radius: f64, turn: f64, climb: f64) -> bool {
    const LEAST_MM: f64 = 1.0e-9;
    (radius * turn).abs() > LEAST_MM && climb.abs() > LEAST_MM
}

pub(crate) fn degrees_to_radians(degrees: f64) -> f64 {
    degrees * cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0
}

#[cfg(test)]
mod tests {
    use super::{distance, distance_at_most, unit_vector};
    use cadmpeg_ir::math::{Point3, Vector3};

    const EPS_UNIT_ROUNDING: f64 = 4.0 * f64::EPSILON;

    #[test]
    fn unit_vector_preserves_direction_across_finite_magnitudes() {
        for magnitude in [f64::from_bits(1), 1e-310, 1e-200, 1.0, 1e200, f64::MAX] {
            for (value, expected) in [
                (
                    [magnitude, -magnitude, 0.0],
                    [
                        std::f64::consts::FRAC_1_SQRT_2,
                        -std::f64::consts::FRAC_1_SQRT_2,
                        0.0,
                    ],
                ),
                (
                    [0.0, magnitude, -magnitude],
                    [
                        0.0,
                        std::f64::consts::FRAC_1_SQRT_2,
                        -std::f64::consts::FRAC_1_SQRT_2,
                    ],
                ),
                (
                    [-magnitude, 0.0, magnitude],
                    [
                        -std::f64::consts::FRAC_1_SQRT_2,
                        0.0,
                        std::f64::consts::FRAC_1_SQRT_2,
                    ],
                ),
                ([magnitude, 0.0, 0.0], [1.0, 0.0, 0.0]),
            ] {
                let result = unit_vector(value).expect("finite nonzero direction");
                for (actual, expected) in
                    <[f64; 3]>::from(*result.as_raw()).into_iter().zip(expected)
                {
                    assert!((actual - expected).abs() <= EPS_UNIT_ROUNDING);
                }
                assert!((result.as_raw().norm() - 1.0).abs() <= EPS_UNIT_ROUNDING);
                let vector_result =
                    unit_vector(Vector3::from(value)).expect("finite nonzero vector direction");
                assert_eq!(vector_result, result);
            }
        }
    }

    #[test]
    fn unit_vector_rejects_nonfinite_components_on_each_axis() {
        assert!(unit_vector([0.0; 3]).is_none());
        assert!(unit_vector(Vector3::new(0.0, 0.0, 0.0)).is_none());
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for axis in 0..3 {
                let mut value = [1.0; 3];
                value[axis] = invalid;
                assert!(unit_vector(value).is_none());
                assert!(unit_vector(Vector3::from(value)).is_none());
            }
        }
    }

    #[test]
    fn distance_preserves_representable_large_and_tiny_separations() {
        for magnitude in [f64::from_bits(1), 1e-310, 1e-200, 1.0, 1e200, f64::MAX] {
            for axis in 0..3 {
                let mut point = [0.0; 3];
                point[axis] = -magnitude;
                assert_eq!(distance(point, [0.0; 3]), magnitude);
                assert_eq!(
                    distance(Point3::from(point), Point3::new(0.0, 0.0, 0.0)),
                    magnitude
                );
            }
        }
        assert_eq!(distance([1.0, 2.0, 3.0], [4.0, 6.0, 3.0]), 5.0);
        assert_eq!(
            distance([f64::MAX, 0.0, 0.0], [-f64::MAX, 0.0, 0.0]),
            f64::INFINITY
        );
    }

    #[test]
    fn distance_thresholds_answer_as_the_distance_does() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let limit = 2.0e-3;
        let scales = [0.0, 1.0e-300, 1.0e-4, 1.0e-3, 2.0e-3, 1.0e-2, 1.0, 1.0e300];
        let mut coordinate = |base: f64| {
            let scale = scales[usize::try_from(next() % 8).expect("index below 8")];
            let unit =
                f64::from(u32::try_from(next() >> 32).expect("high 32 bits")) / f64::from(u32::MAX);
            base + scale * (2.0 * unit - 1.0)
        };
        for _ in 0..5_000 {
            let left = [coordinate(0.0), coordinate(0.0), coordinate(0.0)];
            let right = left.map(&mut coordinate);
            assert_eq!(
                distance_at_most(left, right, limit),
                distance(left, right) <= limit,
                "{left:?} {right:?}"
            );
        }
        for special in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
            assert!(!distance_at_most([0.0, special, 0.0], [0.0; 3], limit));
        }
        assert!(distance_at_most([limit, 0.0, 0.0], [0.0; 3], limit));
    }
}
