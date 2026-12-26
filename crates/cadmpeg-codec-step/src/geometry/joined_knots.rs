// SPDX-License-Identifier: Apache-2.0
//! Encode coincident full-multiplicity joins as shared homogeneous poles.

use cadmpeg_lower::joined_knots::joined_knots;

use crate::writer::Ref;

pub(super) fn continuous_curve_knots(
    points: &mut Vec<Ref>,
    weights: &mut Option<Vec<f64>>,
    knots: &[f64],
    degree: u32,
    periodic: bool,
) -> (Vec<f64>, Vec<usize>) {
    let (values, multiplicities, removed) = joined_knots(knots, degree, periodic, |a, b| {
        points
            .get(a)
            .zip(points.get(b))
            .is_some_and(|(a, b)| a == b)
            && weights.as_ref().is_none_or(|weights| {
                weights
                    .get(a)
                    .zip(weights.get(b))
                    .is_some_and(|(&a, &b)| a > 0.0 && a == b)
            })
    });
    if !removed.is_empty() {
        remove_indices(points, &removed);
        if let Some(weights) = weights {
            remove_indices(weights, &removed);
        }
    }
    (values, multiplicities)
}

fn remove_indices<T>(values: &mut Vec<T>, removed: &[usize]) {
    let mut removed = removed.iter().copied().peekable();
    let mut index = 0;
    values.retain(|_| {
        let keep = removed.peek() != Some(&index);
        if !keep {
            removed.next();
        }
        index += 1;
        keep
    });
}

#[cfg(test)]
mod tests;
