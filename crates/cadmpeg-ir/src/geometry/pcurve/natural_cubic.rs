// SPDX-License-Identifier: Apache-2.0
//! The natural cubic spline through points of a parameter plane.

use super::{PcurveNurbs, PcurveNurbsPoles};
use crate::math::Point2;

impl PcurveNurbs {
    /// The cubic spline through `points` with zero second derivative at both
    /// ends. `spans` holds the parameter length between each two neighbors;
    /// the first point is at zero and each inner point is a single knot.
    /// `None` for fewer than two points, for a span count that does not fit
    /// them, and for a span that is not positive and finite.
    pub fn natural_cubic(points: &[Point2], spans: &[f64]) -> Option<Self> {
        if spans.is_empty()
            || points.len() != spans.len() + 1
            || !spans.iter().all(|span| *span > 0.0 && span.is_finite())
        {
            return None;
        }
        let last = spans.len();
        let slopes = slopes(points, spans);
        let moved =
            |i: usize, delta: [f64; 2]| Point2::new(points[i].u + delta[0], points[i].v + delta[1]);
        let mut poles = Vec::with_capacity(points.len() + 2);
        poles.push(points[0]);
        poles.push(moved(0, slopes[0].map(|slope| spans[0] / 3.0 * slope)));
        for i in 1..last {
            let (before, after) = (spans[i - 1], spans[i]);
            let chord = chord_slope(points, spans, i - 1);
            poles.push(moved(
                i,
                std::array::from_fn(|axis| {
                    let bend = 3.0 * chord[axis] - slopes[i - 1][axis] - slopes[i][axis];
                    (after * bend - before * slopes[i][axis]) / 3.0
                }),
            ));
        }
        poles.push(moved(
            last,
            slopes[last].map(|slope| -spans[last - 1] / 3.0 * slope),
        ));
        poles.push(points[last]);
        let mut knots = Vec::with_capacity(poles.len() + 4);
        knots.extend([0.0; 4]);
        let mut end = 0.0;
        for span in spans {
            end += span;
            knots.push(end);
        }
        knots.extend([end; 3]);
        Self::new(
            3,
            knots,
            PcurveNurbsPoles::Polynomial { points: poles },
            false,
        )
        .ok()
    }
}

/// The slope of the chord from point `i` to the next.
fn chord_slope(points: &[Point2], spans: &[f64], i: usize) -> [f64; 2] {
    [
        (points[i + 1].u - points[i].u) / spans[i],
        (points[i + 1].v - points[i].v) / spans[i],
    ]
}

/// The first derivative at each of `points` of the natural cubic spline over
/// `spans`, by elimination on its tridiagonal system.
fn slopes(points: &[Point2], spans: &[f64]) -> Vec<[f64; 2]> {
    let last = spans.len();
    let chord = |i| chord_slope(points, spans, i);
    // Each eliminated row: the factor of the next slope and the right side.
    let mut rows = Vec::<(f64, [f64; 2])>::with_capacity(points.len());
    for i in 0..=last {
        let (before, own, after, right) = if i == 0 {
            (0.0, 2.0, 1.0, chord(0).map(|value| 3.0 * value))
        } else if i == last {
            (1.0, 2.0, 0.0, chord(last - 1).map(|value| 3.0 * value))
        } else {
            let (left, next) = (spans[i - 1], spans[i]);
            let (a, b) = (chord(i - 1), chord(i));
            (
                next,
                2.0 * (left + next),
                left,
                std::array::from_fn(|axis| 3.0 * (next * a[axis] + left * b[axis])),
            )
        };
        let (factor, known) = rows.last().copied().unwrap_or((0.0, [0.0; 2]));
        let pivot = own - before * factor;
        rows.push((
            after / pivot,
            std::array::from_fn(|axis| (right[axis] - before * known[axis]) / pivot),
        ));
    }
    let mut slopes = vec![[0.0; 2]; points.len()];
    let mut next = [0.0; 2];
    for (slope, (factor, known)) in slopes.iter_mut().zip(&rows).rev() {
        next = std::array::from_fn(|axis| known[axis] - factor * next[axis]);
        *slope = next;
    }
    slopes
}

#[cfg(test)]
mod tests;
