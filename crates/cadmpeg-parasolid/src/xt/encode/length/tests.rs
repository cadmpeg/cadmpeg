// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the written XT length conversion.

use super::{metres, weighted, weighted_metres};

const LENGTH_SCALE: f64 = 0.001;

/// The neighbouring doubles searched for an exact preimage that the
/// conversion does not find.
const SEARCH_ULPS: usize = 16;

/// The reader's product of a metre value and the reciprocal length scale.
fn read_metres(value: f64) -> f64 {
    value * LENGTH_SCALE.recip()
}

/// Millimetre lengths whose metre values step across several binades.
fn lengths() -> impl Iterator<Item = f64> {
    (1..=20_000_i32).map(|step| read_metres(f64::from(step) * 0.000_731_9 - 7.3))
}

/// Pole weights of rational conics and general rational splines.
const WEIGHTS: [f64; 6] = [
    std::f64::consts::FRAC_1_SQRT_2,
    0.5,
    0.866_025_403_784_438_6,
    1.0,
    1.3,
    3.7,
];

/// Whether a double within `SEARCH_ULPS` of `written` reads back to `target`.
fn has_exact_preimage(written: f64, target: f64, read: impl Fn(f64) -> f64) -> bool {
    let mut below = written;
    let mut above = written;
    for _ in 0..=SEARCH_ULPS {
        if read(below) == target || read(above) == target {
            return true;
        }
        below = below.next_down();
        above = above.next_up();
    }
    false
}

/// Whether `value` and `target` differ by at most one unit in the last place.
fn within_one_ulp(value: f64, target: f64) -> bool {
    value == target || value.next_up() == target || value.next_down() == target
}

#[test]
fn a_written_length_reads_back_to_its_millimetre_value() {
    let mut product_misses = 0_usize;
    for millimetres in lengths() {
        assert_eq!(read_metres(metres(millimetres, LENGTH_SCALE)), millimetres);
        if read_metres(millimetres * LENGTH_SCALE) != millimetres {
            product_misses += 1;
        }
    }
    assert!(product_misses > 0);
}

#[test]
fn a_written_homogeneous_value_reads_back_to_its_value_where_a_double_does() {
    let (mut misses, mut product_misses) = (0_usize, 0_usize);
    for weight in WEIGHTS {
        for value in lengths().map(|millimetres| millimetres * LENGTH_SCALE) {
            let read = |homogeneous: f64| homogeneous / weight;
            let written = weighted(value, weight);
            if read(written) != value {
                misses += 1;
                assert!(
                    !has_exact_preimage(written, value, read),
                    "{value} {weight}"
                );
                assert!(within_one_ulp(read(written), value), "{value} {weight}");
            }
            if read(value * weight) != value {
                product_misses += 1;
            }
        }
    }
    assert!(misses <= product_misses);
}

#[test]
fn a_written_rational_pole_reads_back_to_its_millimetre_value_where_a_double_does() {
    let (mut misses, mut product_misses) = (0_usize, 0_usize);
    for weight in WEIGHTS {
        for millimetres in lengths() {
            let read = |homogeneous: f64| read_metres(homogeneous / weight);
            let written = weighted_metres(millimetres, weight, LENGTH_SCALE);
            if read(written) != millimetres {
                misses += 1;
                assert!(
                    !has_exact_preimage(written, millimetres, read),
                    "{millimetres} {weight}"
                );
                assert!(
                    within_one_ulp(read(written), millimetres),
                    "{millimetres} {weight}"
                );
            }
            if read(millimetres * LENGTH_SCALE * weight) != millimetres {
                product_misses += 1;
            }
        }
    }
    assert!(misses < product_misses);
}

#[test]
fn a_unit_weight_writes_the_polynomial_metre_value() {
    for millimetres in lengths() {
        assert_eq!(
            weighted_metres(millimetres, 1.0, LENGTH_SCALE).to_bits(),
            metres(millimetres, LENGTH_SCALE).to_bits()
        );
    }
}

#[test]
fn a_non_finite_estimate_is_written_unchanged() {
    assert!(metres(f64::NAN, LENGTH_SCALE).is_nan());
    assert_eq!(weighted(1.0e300, 1.0e300), f64::INFINITY);
    assert_eq!(
        weighted_metres(1.0e300, 1.0e300, LENGTH_SCALE),
        f64::INFINITY
    );
}
