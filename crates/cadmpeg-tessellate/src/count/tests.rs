// SPDX-License-Identifier: Apache-2.0

use super::{ceil_count, exceeds_limit, SPLIT_RATIO};

/// A whole number of eighth-turns must not gain a seed from last-place noise.
/// A full circle is eight seeds, a semicircle four, a quarter two.
#[test]
fn an_exact_eighth_turn_multiple_is_stable_under_last_place_noise() {
    for (eighths, expected) in [(1.0_f64, 1), (2.0, 2), (4.0, 4), (8.0, 8)] {
        for bits in [
            eighths.to_bits() - 1,
            eighths.to_bits(),
            eighths.to_bits() + 1,
        ] {
            assert_eq!(
                ceil_count(f64::from_bits(bits)),
                Some(expected),
                "{eighths} eighth-turn(s) at bits {bits:#x}"
            );
        }
    }
}

/// A sweep between two eighth-turn boundaries still rounds up.
#[test]
fn a_partial_eighth_turn_rounds_up() {
    for (eighths, expected) in [(0.5, 1), (1.5, 2), (3.5, 4), (7.5, 8)] {
        assert_eq!(
            ceil_count(eighths),
            Some(expected),
            "{eighths} eighth-turns"
        );
    }
}

#[test]
fn a_change_inside_the_split_quantum_does_not_split() {
    let limit = 0.3_f64;
    let over = limit * (1.0 + 0.25 * SPLIT_RATIO);
    assert!(over > limit);
    assert!(!exceeds_limit(over, limit));
}

#[test]
fn a_change_beyond_the_split_quantum_still_splits() {
    let limit = 0.3_f64;
    let over = limit * (1.0 + 2.0 * SPLIT_RATIO);
    assert!(exceeds_limit(over, limit));
    assert!(exceeds_limit(limit + 1.0, limit));
}
