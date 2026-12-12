// SPDX-License-Identifier: Apache-2.0
//! Millimetre-to-metre conversion of written XT lengths.
//!
//! An XT reader multiplies a metre value by the reciprocal of the length
//! scale, and divides a homogeneous coordinate by its weight before that
//! product. Each conversion here writes the double that these reader
//! operations map back to the source value exactly. The candidates are the
//! direct estimate and its two neighbouring doubles. A value with no exact
//! candidate takes the candidate that reads back nearest to it, and a
//! non-finite estimate stays as it is.

/// The metre value that the reader maps back to `millimetres`.
#[must_use]
pub fn metres(millimetres: f64, length_scale: f64) -> f64 {
    let reciprocal = length_scale.recip();
    preimage(millimetres / reciprocal, millimetres, |candidate| {
        candidate * reciprocal
    })
}

/// The homogeneous coordinate that the reader divides by `weight` to get
/// `value`.
#[must_use]
pub fn weighted(value: f64, weight: f64) -> f64 {
    preimage(value * weight, value, |candidate| candidate / weight)
}

/// The homogeneous metre coordinate that the reader divides by `weight` and
/// then maps back to `millimetres`.
#[must_use]
pub fn weighted_metres(millimetres: f64, weight: f64, length_scale: f64) -> f64 {
    let reciprocal = length_scale.recip();
    preimage(
        metres(millimetres, length_scale) * weight,
        millimetres,
        |candidate| candidate / weight * reciprocal,
    )
}

/// The candidate nearest `estimate` that `read` maps closest to `target`.
fn preimage(estimate: f64, target: f64, read: impl Fn(f64) -> f64) -> f64 {
    if !estimate.is_finite() {
        return estimate;
    }
    let error = |candidate: f64| (read(candidate) - target).abs();
    [estimate, estimate.next_down(), estimate.next_up()]
        .into_iter()
        .min_by(|left, right| error(*left).total_cmp(&error(*right)))
        .unwrap_or(estimate)
}

#[cfg(test)]
mod tests;
