// SPDX-License-Identifier: Apache-2.0
//! The natural cubic spline through points of a parameter plane.

use super::{PcurveNurbs, PcurveNurbsPoles};
use crate::math::natural_cubic::second_derivatives;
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
        let values: Vec<_> = points.iter().map(|point| [point.u, point.v]).collect();
        let bends = second_derivatives(spans, &values);
        let slope = |i: usize, axis: usize| {
            let from = i.min(last - 1);
            let chord = (values[from + 1][axis] - values[from][axis]) / spans[from];
            let [here, next] = [bends[from][axis], bends[from + 1][axis]];
            if i < last {
                chord - spans[from] / 6.0 * (2.0 * here + next)
            } else {
                chord + spans[from] / 6.0 * (here + 2.0 * next)
            }
        };
        let mut poles = Vec::with_capacity(points.len() + 2);
        poles.push(points[0]);
        for i in 0..=last {
            let before = i.checked_sub(1).map_or(0.0, |i| spans[i]);
            let after = spans.get(i).copied().unwrap_or(0.0);
            let [u, v] = std::array::from_fn(|axis| {
                values[i][axis] + (after - before) / 3.0 * slope(i, axis)
                    - before * after / 6.0 * bends[i][axis]
            });
            poles.push(Point2::new(u, v));
        }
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

#[cfg(test)]
mod tests;
