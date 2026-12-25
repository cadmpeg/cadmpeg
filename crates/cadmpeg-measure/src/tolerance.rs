// SPDX-License-Identifier: Apache-2.0
//! Named numeric tolerances and the per-face allowance and model tolerance.
//!
//! Each constant has one purpose. Two purposes that share a value keep two
//! constants.

use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;

/// Outer quadrature target relative to `max(|value|, scale^d)`.
pub(crate) const QUADRATURE_RELATIVE_TARGET: f64 = 1.0e-10;

/// Above this estimate relative to `scale^d` the value is
/// `quadrature.not-converged`.
pub(crate) const QUADRATURE_ACCEPTANCE_RELATIVE: f64 = 1.0e-6;

pub(crate) const EXTREMUM_PARAMETER_RESOLUTION: f64 = 1.0e-12;

pub(crate) const INNER_QUADRATURE_RELATIVE_TARGET: f64 = 1.0e-12;

/// A rolling-ball centre is solved when its distances to both supports and
/// to its section plane are within this fraction of the radius plus the
/// centre's largest coordinate magnitude; Newton steps continue while they
/// shrink.
pub(crate) const CANAL_CENTRE_RELATIVE_RESOLUTION: f64 = 1.0e-12;

/// A ball-centre Newton step reads the turn of the section plane, which
/// takes the supports' second partials, where the spine point lies off the
/// ball centre across the section axis by more than this fraction of the
/// smaller support distance times the sine of the contact angle. Below it,
/// a step without the turn contracts the residual by at least this factor.
pub(crate) const CANAL_PLANE_TURN_RELATIVE: f64 = 1.0e-8;

pub(crate) const CANAL_DIFFERENCE_RELATIVE_STEP: f64 = 1.0e-4;

pub(crate) const DOMAIN_ROUNDOFF_RELATIVE: f64 = 1.0e-12;

/// Newton refinement of an inverted surface point stops when its step is
/// below this fraction of the domain span.
pub(crate) const INVERSION_PARAMETER_RESOLUTION: f64 = 1.0e-12;

/// Largest deviation of a Gram entry of a placement's linear part from the
/// Gram matrix of a similarity, relative to the mean squared column length,
/// for which the placement is a similarity. An admitted unit frame deviates
/// from orthonormal by up to about `2e-9` per Gram entry, so this admits a
/// composition of up to four admitted frames.
pub(crate) const SIMILARITY_GRAM_RELATIVE_DEVIATION: f64 = 1.0e-8;

pub(crate) const RIGID_SCALE_DEVIATION: f64 = 1.0e-8;

pub(crate) const COMPARE_OCCURRENCE_SCALE_DEVIATION: f64 = 1.0e-8;

pub(crate) const COMPARE_OCCURRENCE_LINEAR_DEVIATION: f64 = 1.0e-8;

pub(crate) const NESTING_SAMPLE_RELATIVE_DEVIATION: f64 = 1.0e-3;

pub(crate) const MEMBER_OFFSET_RELATIVE: f64 = 1.0e-6;

pub(crate) const TANGENT_WITNESS_ANGLE: f64 = 1.0e-2;

pub(crate) const COMPARE_RELATIVE_FLOOR: f64 = 1.0e-9;

pub(crate) const LOOP_DEGENERATE_RELATIVE_AREA: f64 = 1.0e-12;

pub(crate) const PRINCIPAL_AXIS_RELATIVE_SEPARATION: f64 = 1.0e-6;

pub(crate) const JACOBI_RELATIVE_RESIDUAL: f64 = f64::EPSILON;

/// Rounding units of `f64::EPSILON` charged against the magnitude bound of
/// each triangle term of a mesh flux.
pub(crate) const MESH_FLUX_ROUNDING_UNITS: f64 = 16.0;

/// Rounding allowance for the affine span mean, relative to the sum of
/// absolute products before cancellation. The length formula restricts
/// `z` to keep `atanh(z)` below 3.2 and the slope of the combined shape
/// factor below 6. Each span addition is charged separately.
pub(crate) const ANALYTIC_INNER_ROUNDING_UNITS: f64 = 64.0;

fn largest(values: impl IntoIterator<Item = f64>) -> f64 {
    values.into_iter().fold(0.0, f64::max)
}

pub(crate) fn allowance(linear: f64, local: impl IntoIterator<Item = f64>) -> f64 {
    largest([COINCIDENCE_TOLERANCE, linear].into_iter().chain(local))
}

pub(crate) fn model_tolerance(linear: f64, local: impl IntoIterator<Item = f64>) -> f64 {
    largest(std::iter::once(linear).chain(local))
}

pub(crate) const NURBS_SEAM_RATIO: f64 = 1.0e-6;

#[cfg(test)]
mod tests {
    #[test]
    fn allowance_and_model_tolerance_take_the_largest_stated_tolerance() {
        let linear = 1.0e-7;
        assert_eq!(
            super::allowance(linear, []),
            cadmpeg_ir::units::COINCIDENCE_TOLERANCE
        );
        assert_eq!(super::allowance(linear, [0.5]), 0.5);
        assert_eq!(super::model_tolerance(linear, []), linear);
        assert_eq!(super::model_tolerance(linear, [2.0e-6, 1.0e-6]), 2.0e-6);
    }
}
