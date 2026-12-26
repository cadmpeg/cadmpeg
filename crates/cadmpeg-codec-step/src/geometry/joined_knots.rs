// SPDX-License-Identifier: Apache-2.0
//! Encode coincident full-multiplicity joins as shared homogeneous poles.

use crate::writer::Ref;

/// The distinct knots of one direction, their multiplicities, and the ascending
/// indices of the poles that the record leaves out.
///
/// ISO 10303-42 admits no interior multiplicity above `degree`. A join of
/// multiplicity `degree + 1` between two poles that are the same, by
/// `same_pole`, is a join of multiplicity `degree` at one of them.
pub(super) fn joined_knots(
    knots: &[f64],
    degree: u32,
    periodic: bool,
    same_pole: impl Fn(usize, usize) -> bool,
) -> (Vec<f64>, Vec<usize>, Vec<usize>) {
    let (values, mut multiplicities) = super::compress_knots(knots);
    let mut removed = Vec::new();
    let full = usize::try_from(degree)
        .ok()
        .and_then(|degree| degree.checked_add(1));
    let (Some(full), Some(last)) = (full, multiplicities.len().checked_sub(1)) else {
        return (values, multiplicities, removed);
    };
    if periodic || degree == 0 {
        return (values, multiplicities, removed);
    }
    let mut prefix = 0_usize;
    for (index, multiplicity) in multiplicities.iter_mut().enumerate() {
        let original = *multiplicity;
        if index > 0
            && index < last
            && original == full
            && prefix > 0
            && same_pole(prefix - 1, prefix)
        {
            *multiplicity -= 1;
            removed.push(prefix);
        }
        let Some(next) = prefix.checked_add(original) else {
            break;
        };
        prefix = next;
    }
    (values, multiplicities, removed)
}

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
