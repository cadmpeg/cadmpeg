// SPDX-License-Identifier: Apache-2.0
//! The least value of a function of one parameter.
//!
//! A `value` is infinite where the function has none. An error from `value` ends
//! the search.

use super::interpolate;

/// The part of a bracket that a golden-section step keeps.
const KEPT_SHARE: f64 = 0.618_033_988_749_894_9;

/// A parameter and the value of a function there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Minimum {
    /// Where the value is.
    pub parameter: f64,
    /// The value.
    pub value: f64,
}

/// The least value found from `least` on by at most `steps` golden-section steps
/// between the two parameters of `bracket`. The search ends early at a value of
/// `enough` or less, and where the bracket has no room for two more parameters.
///
/// # Errors
///
/// Propagates the error of `value`.
pub fn narrowed<E>(
    bracket: [f64; 2],
    mut least: Minimum,
    steps: u32,
    enough: f64,
    mut value: impl FnMut(f64) -> Result<f64, E>,
) -> Result<Minimum, E> {
    let [mut low, mut high] = bracket;
    if low > high {
        (low, high) = (high, low);
    }
    let first = |low, high| inside(low, high, 1.0 - KEPT_SHARE);
    let second = |low, high| inside(low, high, KEPT_SHARE);
    let mut measure = |parameter: f64, least: &mut Minimum| -> Result<f64, E> {
        let value = value(parameter)?;
        if value < least.value {
            *least = Minimum { parameter, value };
        }
        Ok(value)
    };
    let (Some(mut left), Some(mut right)) = (first(low, high), second(low, high)) else {
        return Ok(least);
    };
    let mut at = [measure(left, &mut least)?, measure(right, &mut least)?];
    for _ in 0..steps {
        if least.value <= enough || left >= right {
            break;
        }
        if at[0] <= at[1] {
            high = right;
            (right, at[1]) = (left, at[0]);
            let Some(next) = first(low, high) else {
                break;
            };
            left = next;
            at[0] = measure(left, &mut least)?;
        } else {
            low = left;
            (left, at[0]) = (right, at[1]);
            let Some(next) = second(low, high) else {
                break;
            };
            right = next;
            at[1] = measure(right, &mut least)?;
        }
    }
    Ok(least)
}

/// The least value over `range`: the least of `samples + 1` even samples, both
/// ends included, [`narrowed`] between the samples beside it. Where an end is the
/// least sample and the other end is nearer to it than the sample beside it, as
/// on a closed curve, the search goes on beside the other end. `None` where no
/// sample has a finite value.
///
/// # Errors
///
/// Propagates the error of `value`.
pub fn sampled<E>(
    range: [f64; 2],
    samples: u32,
    steps: u32,
    enough: f64,
    mut value: impl FnMut(f64) -> Result<f64, E>,
) -> Result<Option<Minimum>, E> {
    let at = |index: u32| {
        interpolate(
            range[0],
            range[1],
            f64::from(index) / f64::from(samples.max(1)),
        )
    };
    let mut nearest: Option<(u32, Minimum)> = None;
    // The values at each end and beside it.
    let mut ends = [[f64::INFINITY; 2]; 2];
    for index in 0..=samples {
        let Some(parameter) = at(index) else {
            return Ok(None);
        };
        let parameter = parameter.get();
        let value = value(parameter)?;
        for (end, distance) in ends.iter_mut().zip([index, samples - index]) {
            if let Some(end) = usize::try_from(distance)
                .ok()
                .and_then(|at| end.get_mut(at))
            {
                *end = value;
            }
        }
        if value < nearest.map_or(f64::INFINITY, |(_, least)| least.value) {
            nearest = Some((index, Minimum { parameter, value }));
            if value <= enough {
                break;
            }
        }
    }
    let Some((index, least)) = nearest else {
        return Ok(None);
    };
    if least.value <= enough {
        return Ok(Some(least));
    }
    let beside = |index: u32| {
        let own = at(index).map_or(least.parameter, crate::scalar::FiniteReal::get);
        let before = index.checked_sub(1).and_then(at);
        let after = Some(index + 1).filter(|next| *next <= samples).and_then(at);
        [before, after].map(|end| end.map_or(own, crate::scalar::FiniteReal::get))
    };
    let least = narrowed(beside(index), least, steps, enough, &mut value)?;
    let [[first, second], [last, last_but_one]] = ends;
    let other = match index {
        0 if last < second => samples,
        _ if index == samples && first < last_but_one => 0,
        _ => return Ok(Some(least)),
    };
    narrowed(beside(other), least, steps, enough, value).map(Some)
}

/// The least value over `range` split at every distinct interior knot of
/// `knots` (non-decreasing). When `knots` holds no interior knot, calls
/// [`sampled`] directly so closed-range seam wrapping applies. Each span uses
/// `samples_per_span` even samples and `steps` golden-section steps.
///
/// # Errors
///
/// Propagates the error of `value`.
pub fn sampled_spans<E>(
    range: [f64; 2],
    knots: &[f64],
    samples_per_span: u32,
    steps: u32,
    enough: f64,
    mut value: impl FnMut(f64) -> Result<f64, E>,
) -> Result<Option<Minimum>, E> {
    let [low, high] = if range[0] <= range[1] {
        range
    } else {
        [range[1], range[0]]
    };
    let mut best: Option<Minimum> = None;
    let mut start = low;
    let mut split = false;
    for next in knots
        .iter()
        .copied()
        .filter(|knot| *knot > low && *knot < high)
    {
        if next <= start {
            continue;
        }
        split = true;
        if let Some(found) = sampled([start, next], samples_per_span, steps, enough, &mut value)? {
            if best.is_none_or(|current| found.value < current.value) {
                best = Some(found);
                if found.value <= enough {
                    return Ok(best);
                }
            }
        }
        start = next;
    }
    if !split {
        return sampled(range, samples_per_span, steps, enough, value);
    }
    if let Some(found) = sampled([start, high], samples_per_span, steps, enough, value)? {
        if best.is_none_or(|current| found.value < current.value) {
            best = Some(found);
        }
    }
    Ok(best)
}

/// The parameter at `share` of the way from `low` to `high`, where it lies
/// between them.
fn inside(low: f64, high: f64, share: f64) -> Option<f64> {
    interpolate(low, high, share)
        .map(crate::scalar::FiniteReal::get)
        .filter(|parameter| low < *parameter && *parameter < high)
}

#[cfg(test)]
mod tests {
    use super::{narrowed, sampled, Minimum};
    use std::convert::Infallible;

    const NEVER: f64 = f64::NEG_INFINITY;
    const EPS_PARAMETER: f64 = 1.0e-14;

    #[test]
    fn a_minimum_between_samples_or_at_an_end_stays_in_the_range() {
        for (least, expected) in [(0.3, 0.3), (-0.5, 0.0), (1.5, 1.0), (0.999, 0.999)] {
            for range in [[0.0, 1.0], [1.0, 0.0]] {
                let found = sampled(range, 16, 64, NEVER, |at| {
                    assert!((0.0..=1.0).contains(&at));
                    Ok::<_, Infallible>((at - least).abs())
                });
                let found = found.unwrap().expect("a finite value");
                assert!((found.parameter - expected).abs() <= EPS_PARAMETER);
                assert_eq!(found.value, (found.parameter - least).abs());
            }
        }
    }

    #[test]
    fn a_minimum_beside_the_seam_of_a_closed_range_is_found_from_either_end() {
        let turn = std::f64::consts::TAU;
        for expected in [0.02, turn - 0.02] {
            let found = sampled([0.0, turn], 16, 64, NEVER, |at: f64| {
                Ok::<_, Infallible>((0.5 * (at - expected)).sin().abs())
            });
            let found = found.unwrap().expect("a finite value");
            assert!((found.parameter - expected).abs() <= EPS_PARAMETER);
        }
    }

    #[test]
    fn the_search_ends_at_a_value_that_is_near_enough() {
        let mut calls = 0;
        let found = sampled([0.0, 1.0], 4, 64, 0.01, |at: f64| {
            calls += 1;
            Ok::<_, Infallible>((at - 0.3).abs())
        });
        assert!(found.unwrap().expect("a finite value").value <= 0.01);
        assert!(calls < 20);
    }

    #[test]
    fn a_missing_value_is_no_minimum_and_an_error_ends_the_search() {
        let hole = |at: f64| Ok::<_, Infallible>(if at < 0.6 { f64::INFINITY } else { at });
        let found = sampled([0.0, 1.0], 4, 64, NEVER, hole).unwrap();
        assert!((found.expect("a finite value").parameter - 0.6).abs() <= EPS_PARAMETER);
        let none = |_: f64| Ok::<_, Infallible>(f64::INFINITY);
        assert_eq!(sampled([0.0, 1.0], 4, 64, NEVER, none).unwrap(), None);
        assert_eq!(
            sampled([0.0, 1.0], 4, 64, NEVER, |_| Err("stop")),
            Err("stop")
        );
    }

    #[test]
    fn a_wide_bracket_does_not_overflow_and_a_point_bracket_keeps_the_start() {
        let start = Minimum {
            parameter: 1.0e308,
            value: 2.0e307,
        };
        let value = |at: f64| Ok::<_, Infallible>((at / 10.0 - 8.0e306).abs());
        let found = narrowed([-1.7e308, 1.7e308], start, 128, NEVER, value).unwrap();
        assert!((found.parameter / 8.0e307 - 1.0).abs() <= EPS_PARAMETER);
        let kept = narrowed([1.0, 1.0], start, 128, NEVER, |_| {
            Err::<f64, _>("no parameter lies inside a point")
        });
        assert_eq!(kept, Ok(start));
    }

    #[test]
    fn sampled_spans_finds_a_dip_inside_one_of_many_spans() {
        let knots: Vec<f64> = (0..=100).map(f64::from).collect();
        let dip = |t: f64| {
            let d = (t - 50.35).abs();
            Ok::<_, Infallible>(if d < 0.25 { d } else { 1.0 })
        };
        let found = super::sampled_spans([0.0, 100.0], &knots, 8, 48, NEVER, dip)
            .unwrap()
            .expect("minimum on span 50");
        assert!((found.parameter - 50.35).abs() <= 1.0e-10);
        assert!(found.value <= 1.0e-10);
    }
}
