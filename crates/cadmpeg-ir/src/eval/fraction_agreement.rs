// SPDX-License-Identifier: Apache-2.0
//! Two curves compared at fixed fractions of their ranges.

use std::cmp::Ordering;

use crate::math::Point3;

/// The fractions of a range at which two curves are compared.
pub const AGREEMENT_FRACTIONS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// Whether the points of `first` and `second` at each of
/// [`AGREEMENT_FRACTIONS`] lie within `tolerance`. `None` where a point does
/// not evaluate.
///
/// # Errors
///
/// Returns the first error of `first` or `second`.
pub fn agree_at_fractions<E>(
    mut first: impl FnMut(f64) -> Result<Option<Point3>, E>,
    mut second: impl FnMut(f64) -> Result<Option<Point3>, E>,
    tolerance: f64,
) -> Result<Option<bool>, E> {
    for fraction in AGREEMENT_FRACTIONS {
        let (Some(first), Some(second)) = (first(fraction)?, second(fraction)?) else {
            return Ok(None);
        };
        // A distance that is not a number is past every tolerance.
        if !matches!(
            first.distance(second).partial_cmp(&tolerance),
            Some(Ordering::Less | Ordering::Equal)
        ) {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

#[cfg(test)]
mod tests;
