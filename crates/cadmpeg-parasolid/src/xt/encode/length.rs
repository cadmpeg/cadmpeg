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

use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsPoles3};
use cadmpeg_ir::units::FinitePoint3;

/// Runs of equal knots paired with their multiplicity.
pub(crate) fn unique_knots(knots: &[f64]) -> Vec<(f64, usize)> {
    let mut unique: Vec<(f64, usize)> = Vec::new();
    for &knot in knots {
        if let Some((previous, multiplicity)) = unique.last_mut() {
            if *previous == knot {
                *multiplicity += 1;
                continue;
            }
        }
        unique.push((knot, 1));
    }
    unique
}

pub(crate) fn curve_homogeneous_poles(
    poles: &NurbsPoles3<FinitePoint3>,
    scale: f64,
) -> Option<Vec<f64>> {
    match poles {
        NurbsPoles3::Polynomial { points } => {
            homogeneous_poles(points.iter().map(|&p| (p, None)), scale)
        }
        NurbsPoles3::Rational { points } => homogeneous_poles(
            points.iter().map(|p| (p.point, Some(p.weight.get()))),
            scale,
        ),
    }
}

pub(crate) fn grid_homogeneous_poles(
    poles: &NurbsPoleGrid<FinitePoint3>,
    scale: f64,
) -> Option<Vec<f64>> {
    match poles {
        NurbsPoleGrid::Polynomial { rows } => {
            homogeneous_poles(rows.iter().flatten().map(|&p| (p, None)), scale)
        }
        NurbsPoleGrid::Rational { rows } => homogeneous_poles(
            rows.iter()
                .flatten()
                .map(|p| (p.point, Some(p.weight.get()))),
            scale,
        ),
    }
}

fn homogeneous_poles(
    poles: impl Iterator<Item = (FinitePoint3, Option<f64>)>,
    scale: f64,
) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    for (point, weight) in poles {
        let point = point.get();
        if weight.is_some_and(|w| w.abs() <= f64::EPSILON) {
            return None;
        }
        let homogeneous = [point.x, point.y, point.z].map(|value| match weight {
            Some(w) => weighted_metres(value, w, scale),
            None => metres(value, scale),
        });
        if !homogeneous.iter().all(|value| value.is_finite()) {
            return None;
        }
        out.extend(homogeneous);
        if let Some(w) = weight {
            out.push(w);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
