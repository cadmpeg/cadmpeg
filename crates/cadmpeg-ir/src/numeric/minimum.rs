// SPDX-License-Identifier: Apache-2.0
//! The least value of a function of one parameter.
//!
//! A `value` is infinite where the function has none. An error from `value` ends
//! the search.

use crate::scalar::interpolate;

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

/// Narrows the least of pre-evaluated `values` at `parameters` between its
/// neighbouring samples. On a closed curve where the first and last samples
/// coincide, also searches beside the opposite end.
///
/// # Errors
///
/// Propagates the error of `value`.
pub fn refine_sampled<E>(
    parameters: &[f64],
    values: &[f64],
    steps: u32,
    enough: f64,
    mut value: impl FnMut(f64) -> Result<f64, E>,
) -> Result<Option<Minimum>, E> {
    let Some((closest, least)) = values
        .iter()
        .copied()
        .enumerate()
        .min_by(|left, right| left.1.total_cmp(&right.1))
    else {
        return Ok(None);
    };
    let beside = |index: Option<usize>| {
        index
            .and_then(|index| parameters.get(index))
            .copied()
            .unwrap_or(parameters[closest])
    };
    let start = Minimum {
        parameter: parameters[closest],
        value: least,
    };
    let bracket = [
        beside(closest.checked_sub(1)),
        beside(closest.checked_add(1)),
    ];
    let least = narrowed(bracket, start, steps, enough, &mut value)?;
    let last = values.len() - 1;
    let far_side = match closest {
        0 if last > 1 && values[last] < values[1] => [last - 1, last],
        _ if closest == last && last > 1 && values[0] < values[last - 1] => [0, 1],
        _ => return Ok(Some(least)),
    };
    let bracket = far_side.map(|index| beside(Some(index)));
    narrowed(bracket, least, steps, enough, value).map(Some)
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
    let mut nearest: Option<Minimum> = None;
    let mut window: [(f64, f64); 3] = [(0.0, f64::INFINITY); 3];
    let mut plateau: Option<f64> = None;
    let rank = |v: f64| if v.is_finite() { v } else { f64::INFINITY };
    let update = |candidate: Minimum, nearest: &mut Option<Minimum>| {
        if candidate.value.is_finite()
            && candidate.value < nearest.map_or(f64::INFINITY, |least| least.value)
        {
            *nearest = Some(candidate);
        }
    };
    for index in 0..=samples {
        let Some(parameter) = at(index) else {
            return Ok(None);
        };
        let parameter = parameter.get();
        let sampled_value = value(parameter)?;
        update(
            Minimum {
                parameter,
                value: sampled_value,
            },
            &mut nearest,
        );
        if sampled_value <= enough {
            return Ok(nearest);
        }
        window[0] = window[1];
        window[1] = window[2];
        window[2] = (parameter, sampled_value);
        let cur = window[1].1;
        let is_local_min = if index == 1 {
            cur.is_finite() && cur < rank(window[2].1)
        } else if index >= 2 {
            cur.is_finite() && cur <= rank(window[0].1) && cur <= rank(window[2].1)
        } else {
            false
        };
        if is_local_min {
            if plateau == Some(cur) {
                continue;
            }
            let flat = index >= 2 && cur == window[0].1 && cur == window[2].1;
            let bracket = if index == 1 {
                [window[1].0, window[2].0]
            } else {
                [window[0].0, window[2].0]
            };
            let start = Minimum {
                parameter: window[1].0,
                value: cur,
            };
            update(
                narrowed(bracket, start, steps, enough, &mut value)?,
                &mut nearest,
            );
            plateau = flat.then_some(cur);
        } else if index >= 2 {
            plateau = None;
        }
        if nearest.is_some_and(|least| least.value <= enough) {
            return Ok(nearest);
        }
    }
    let last = window[2].1;
    if samples >= 1 && last.is_finite() && last <= rank(window[1].1) && plateau != Some(last) {
        let start = Minimum {
            parameter: window[2].0,
            value: last,
        };
        let narrowed_min = narrowed([window[1].0, window[2].0], start, steps, enough, &mut value)?;
        update(narrowed_min, &mut nearest);
    }
    Ok(nearest)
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
    fn a_deeper_local_minimum_between_higher_samples_is_narrowed() {
        // At t = 0.5 the sample sits at 1.0 (unique lowest sample on 8 steps).
        // Around t = 0.1875 (between 0.125 and 0.25) a deeper narrow dip reaches 0.01.
        let found = sampled([0.0, 1.0], 8, 64, NEVER, |at: f64| {
            let main: f64 = if (at - 0.5).abs() < 0.01 { 1.0 } else { 1.2 };
            let dip = (at - 0.1875).abs() * 20.0 + 0.01;
            Ok::<_, Infallible>(main.min(dip))
        })
        .unwrap()
        .expect("a finite value");
        assert!((found.parameter - 0.1875).abs() <= EPS_PARAMETER);
        assert!((found.value - 0.01).abs() <= 20.0 * EPS_PARAMETER);
    }

    #[test]
    fn a_constant_function_refines_once_and_a_sample_beside_nan_is_narrowed() {
        let mut calls = 0_usize;
        let flat = sampled([0.0, 1.0], 64, 48, NEVER, |_| {
            calls += 1;
            Ok::<_, Infallible>(1.0)
        })
        .unwrap()
        .expect("constant value");
        assert_eq!(flat.value, 1.0);
        assert!(calls <= 230, "constant function took {calls} evaluations");

        let found = sampled([0.0, 1.0], 8, 64, NEVER, |at: f64| {
            let v = if at == 0.25 {
                f64::NAN
            } else if (at - 0.3125).abs() < 0.06 {
                (at - 0.3125).abs() * 8.0 + 0.1
            } else {
                0.8
            };
            Ok::<_, Infallible>(v)
        })
        .unwrap()
        .expect("minimum beside NaN");
        assert!(
            (found.parameter - 0.3125).abs() <= 1e-6 && (found.value - 0.1).abs() <= 1e-5,
            "got {found:?}"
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
