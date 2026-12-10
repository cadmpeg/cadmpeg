// SPDX-License-Identifier: Apache-2.0
//! `offset` states the bits of its `product_sum` form for every coordinate.

use crate::eval::{offset, summed_offset};
use crate::math::{Point3, Vector3};

/// Coordinates that reach every branch of the sum: zeros, subnormals,
/// values near the ends of the finite range, non-finite values, and values
/// that cancel one another.
const VALUES: [f64; 16] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.1,
    -0.3,
    3.0e-310,
    -2.5e-320,
    1.0e300,
    -1.5e308,
    f64::MAX,
    f64::MIN_POSITIVE,
    f64::INFINITY,
    f64::NAN,
    7.25e3,
    -7.25e3,
];

#[test]
fn offset_has_the_bits_of_its_summed_form() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let pick = VALUES[usize::try_from(state % 16).unwrap()];
        // Scale some values by an inexact factor so sums round.
        if state & 0x30 == 0 {
            pick * 1.000_000_000_000_1
        } else {
            pick
        }
    };
    for _ in 0..200_000 {
        let base = Point3::new(next(), next(), next());
        let count = usize::try_from(next().to_bits() % 4).unwrap();
        let terms: Vec<(f64, Vector3)> = (0..count)
            .map(|_| (next(), Vector3::new(next(), next(), next())))
            .collect();
        let point = offset(base, &terms);
        let summed = [
            summed_offset(base.x, &terms, |v| v.x),
            summed_offset(base.y, &terms, |v| v.y),
            summed_offset(base.z, &terms, |v| v.z),
        ];
        assert_eq!(
            [point.x, point.y, point.z].map(f64::to_bits),
            summed.map(f64::to_bits),
            "{base:?} {terms:?}"
        );
    }
}

#[test]
fn offset_settles_a_cancelling_coordinate_through_the_exact_sum() {
    let base = Point3::new(1.0, 0.1, -3.0);
    let terms = [
        (1.0, Vector3::new(-1.0, 0.2, 1.0)),
        (1.0e-17, Vector3::new(1.0, -0.3, 3.0)),
    ];
    let point = offset(base, &terms);
    assert_eq!(
        point.x.to_bits(),
        summed_offset(base.x, &terms, |v| v.x).to_bits()
    );
    assert_eq!(point.x, 1.0e-17);
}
