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

pub(crate) const CANAL_CENTRE_RELATIVE_RESOLUTION: f64 = 1.0e-12;

pub(crate) const CANAL_PLANE_TURN_RELATIVE: f64 = 1.0e-8;

pub(crate) const CANAL_DIFFERENCE_RELATIVE_STEP: f64 = 1.0e-4;

pub(crate) const DOMAIN_ROUNDOFF_RELATIVE: f64 = 1.0e-12;

pub(crate) const INVERSION_PARAMETER_RESOLUTION: f64 = 1.0e-12;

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
