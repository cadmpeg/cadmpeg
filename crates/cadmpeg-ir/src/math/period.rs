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

/// Why a span of periodic lifts could not be enumerated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiftError {
    /// A coordinate or the period is non-finite, or the period is not positive.
    NonFinite,
    /// Adding one period does not change the values at this magnitude.
    Unresolved,
    /// The span covers more whole periods than the caller's cap.
    Exhausted,
}

/// Validates that `values` and `period` are finite, `period > 0`, and that
/// adding `period` changes the largest magnitude in `values`.
pub fn check_period_resolution(values: &[f64], period: f64) -> Result<(), LiftError> {
    if !(period.is_finite() && period > 0.0) || values.iter().any(|value| !value.is_finite()) {
        return Err(LiftError::NonFinite);
    }
    let magnitude = values
        .iter()
        .fold(0.0_f64, |most, value| most.max(value.abs()));
    if magnitude + period == magnitude {
        return Err(LiftError::Unresolved);
    }
    Ok(())
}

/// Integer lifts `value + k * period` within `[low, high)` (or `[low, high]`
/// when `inclusive_high` is true), bounded by `max_lifts`.
#[derive(Debug, Clone)]
pub struct PeriodLifts {
    start: f64,
    period: f64,
    step: f64,
    left: usize,
    low: f64,
    high: f64,
    inclusive_high: bool,
}

impl PeriodLifts {
    /// Lifts in `[low, high)` (or `[low, high]` if `inclusive_high`), starting
    /// one period below the first multiple and ending one above the last so
    /// rounding drops no lift.
    pub fn in_span(
        value: f64,
        [low, high]: [f64; 2],
        period: f64,
        max_lifts: usize,
        inclusive_high: bool,
    ) -> Result<Self, LiftError> {
        check_period_resolution(&[value, low, high], period)?;
        let first = ((low - value) / period).ceil();
        let last = ((high - value) / period).floor();
        let raw = (last - first + 1.0).max(0.0);
        let count = cadmpeg_core::convert::truncate_f64_to_usize(raw)
            .filter(|&count| count <= max_lifts)
            .ok_or(LiftError::Exhausted)?;
        Ok(Self {
            start: value + first * period,
            period,
            step: -1.0,
            left: count + 2,
            low,
            high,
            inclusive_high,
        })
    }

    /// Single non-periodic value `value`, yielded only when inside `[low, high)`
    /// (or `[low, high]` if `inclusive_high`).
    pub const fn fixed(value: f64, [low, high]: [f64; 2], inclusive_high: bool) -> Self {
        Self {
            start: value,
            period: 0.0,
            step: 0.0,
            left: 1,
            low,
            high,
            inclusive_high,
        }
    }
}

impl Iterator for PeriodLifts {
    type Item = f64;

    fn next(&mut self) -> Option<f64> {
        while let Some(left) = self.left.checked_sub(1) {
            self.left = left;
            let lift = self.start + self.step * self.period;
            self.step += 1.0;
            let within_high = if self.inclusive_high {
                lift <= self.high
            } else {
                lift < self.high
            };
            if lift >= self.low && within_high {
                return Some(lift);
            }
        }
        None
    }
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

    #[test]
    fn period_lifts_cover_all_overlapping_periods_and_refuse_invalid_spans() {
        use super::{LiftError, PeriodLifts};
        let lifts: Vec<f64> = PeriodLifts::in_span(0.2, [0.0, 7.0], TAU, 16, true)
            .unwrap()
            .collect();
        assert_eq!(lifts.len(), 2);
        assert!((lifts[0] - 0.2).abs() < 1.0e-12);
        assert!((lifts[1] - (0.2 + TAU)).abs() < 1.0e-12);
        assert_eq!(
            PeriodLifts::in_span(0.0, [0.0, 1.0e12], TAU, 16, false).unwrap_err(),
            LiftError::Exhausted
        );
        let big = 2.0_f64.powi(57);
        assert_eq!(
            PeriodLifts::in_span(big, [big, big + 1024.0], TAU, 16, true).unwrap_err(),
            LiftError::Unresolved
        );
        assert_eq!(
            PeriodLifts::in_span(f64::NAN, [0.0, 1.0], TAU, 16, true).unwrap_err(),
            LiftError::NonFinite
        );
    }
}
