// SPDX-License-Identifier: Apache-2.0
//! Whole periods of an angle or of the parameter of a closed curve.

/// The whole periods nearest `gap`, as a length. A gap of half a period away
/// from zero counts as a whole one. Zero for a period that is not positive and
/// finite.
#[must_use]
pub fn whole_periods(gap: f64, period: f64) -> f64 {
    if period > 0.0 && period.is_finite() {
        (gap / period).round() * period
    } else {
        0.0
    }
}

/// `value` moved by whole periods to its place nearest `reference`. A value
/// half a period from `reference` moves over it. A period that is not positive
/// and finite leaves `value` where it is.
#[must_use]
pub fn nearest_turn(value: f64, reference: f64, period: f64) -> f64 {
    let direct = value + whole_periods(reference - value, period);
    if direct.is_finite() || !value.is_finite() || !reference.is_finite() {
        return direct;
    }
    // The difference of the two leaves the range of f64, their remainders do
    // not.
    let mut delta = value.rem_euclid(period) - reference.rem_euclid(period);
    let half = period * 0.5;
    if delta > half || (delta == half && reference < value) {
        delta -= period;
    } else if delta < -half || (delta == -half && reference > value) {
        delta += period;
    }
    let lifted = reference + delta;
    if lifted.is_finite() {
        lifted
    } else {
        (reference - period.copysign(delta)) + delta
    }
}

/// [`nearest_turn`] on an axis that may have no period.
#[must_use]
pub fn nearest_lift(value: f64, reference: f64, period: Option<f64>) -> f64 {
    period.map_or(value, |period| nearest_turn(value, reference, period))
}

#[cfg(test)]
mod tests {
    use super::{nearest_lift, nearest_turn, whole_periods};
    use std::f64::consts::{PI, TAU};

    #[test]
    fn a_value_moves_by_whole_periods_to_the_reference() {
        for (value, reference, expected) in [
            (0.1, 0.2, 0.1),
            (0.1, TAU, TAU + 0.1),
            (TAU - 0.1, 0.0, -0.1),
            (0.5, -3.0 * TAU, 0.5 - 3.0 * TAU),
        ] {
            let moved = nearest_turn(value, reference, TAU);
            assert!((moved - expected).abs() <= 1.0e-12, "{moved}");
        }
        assert_eq!(nearest_lift(7.0, 0.0, None), 7.0);
        assert_eq!(nearest_lift(7.0, 0.0, Some(5.0)), 2.0);
    }

    #[test]
    fn a_value_half_a_period_away_moves_over_the_reference() {
        assert_eq!(nearest_turn(0.0, 1.0, 2.0), 2.0);
        assert_eq!(nearest_turn(0.0, -1.0, 2.0), -2.0);
        assert_eq!(whole_periods(PI, TAU), TAU);
        assert_eq!(whole_periods(-PI, TAU), -TAU);
    }

    #[test]
    fn an_overflowing_difference_keeps_a_finite_lift() {
        let lifted = nearest_turn(-1e308, 1e308, 1e307);
        assert!((lifted / 1e308 - 1.0).abs() < 4.0 * f64::EPSILON);
    }

    #[test]
    fn a_period_that_is_no_length_moves_nothing() {
        for period in [0.0, -1.0, f64::INFINITY, f64::NAN] {
            assert_eq!(whole_periods(9.0, period), 0.0);
            assert_eq!(nearest_turn(9.0, 1.0, period), 9.0);
        }
    }
}
