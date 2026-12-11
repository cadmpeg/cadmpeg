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

/// Root refinement width relative to the searched interval.
pub(crate) const EXTREMUM_PARAMETER_RESOLUTION: f64 = 1.0e-12;

/// Generic inner area integral target relative to the inner integral's
/// own magnitude.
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

/// The difference step of a canal's spine partial, relative to the spine's
/// domain width.
pub(crate) const CANAL_DIFFERENCE_RELATIVE_STEP: f64 = 1.0e-4;

/// A NURBS parameter outside its domain by at most this fraction of the
/// domain width, or of one unit for a narrower domain, is roundoff, and the
/// column evaluation reads it at the domain end.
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

/// Largest deviation of a similarity's uniform scale from 1 for which the
/// placement is rigid.
pub(crate) const RIGID_SCALE_DEVIATION: f64 = 1.0e-8;

/// Largest deviation of the length of an axis of an occurrence's transform
/// from 1 for which the occurrence is taken as unscaled.
pub(crate) const COMPARE_OCCURRENCE_SCALE_DEVIATION: f64 = 1.0e-8;

/// Largest deviation of an entry of an occurrence's effective linear part
/// from the identity for which an ID-free comparison takes the occurrence
/// as unrotated.
pub(crate) const COMPARE_OCCURRENCE_LINEAR_DEVIATION: f64 = 1.0e-8;

/// Polyline deviation for winding numbers and the membership walk, relative
/// to the loop's parameter-space box diagonal.
pub(crate) const NESTING_SAMPLE_RELATIVE_DEVIATION: f64 = 1.0e-3;

/// Offset of a membership reference point from its loop segment, relative
/// to the loop's parameter-space box diagonal.
pub(crate) const MEMBER_OFFSET_RELATIVE: f64 = 1.0e-6;

/// Normals parallel within this angle, in radians, make an edge a tangent
/// witness.
pub(crate) const TANGENT_WITNESS_ANGLE: f64 = 1.0e-2;

/// Default relative floor of an ID-free comparison's tolerance.
pub(crate) const COMPARE_RELATIVE_FLOOR: f64 = 1.0e-9;

/// A ring loop that encloses less than this fraction of its 3D box diagonal
/// squared encloses no area.
pub(crate) const LOOP_DEGENERATE_RELATIVE_AREA: f64 = 1.0e-12;

/// Principal moments closer than this fraction of the largest moment, plus
/// their error terms, leave the principal axes undetermined.
pub(crate) const PRINCIPAL_AXIS_RELATIVE_SEPARATION: f64 = 1.0e-6;

/// A cyclic Jacobi sweep stops when the off-diagonal norm is below this
/// fraction of the matrix norm.
pub(crate) const JACOBI_RELATIVE_RESIDUAL: f64 = f64::EPSILON;

/// Rounding units of `f64::EPSILON` charged against the magnitude bound of
/// each triangle term of a mesh flux.
pub(crate) const MESH_FLUX_ROUNDING_UNITS: f64 = 16.0;

/// Rounding units of `f64::EPSILON` charged against the intermediate and
/// final magnitudes of an inner integral that an affine span integrates in
/// closed form. The quotient of the antiderivative difference by the
/// magnitude it was formed from is small, so the units cover that quotient.
pub(crate) const ANALYTIC_INNER_ROUNDING_UNITS: f64 = 64.0;

/// Largest of the inputs, ignoring absent ones.
fn largest(values: impl IntoIterator<Item = f64>) -> f64 {
    values.into_iter().fold(0.0, f64::max)
}

/// The acceptance allowance α of a face: the coincidence tolerance, the
/// document linear tolerance, and the face, edge and vertex tolerances. α is
/// an acceptance gate only; it does not enter model uncertainty.
pub(crate) fn allowance(linear: f64, local: impl IntoIterator<Item = f64>) -> f64 {
    largest([COINCIDENCE_TOLERANCE, linear].into_iter().chain(local))
}

/// The model tolerance τ of a face: the document linear tolerance and the
/// face, edge, vertex and fit tolerances. τ enters model uncertainty.
pub(crate) fn model_tolerance(linear: f64, local: impl IntoIterator<Item = f64>) -> f64 {
    largest(std::iter::once(linear).chain(local))
}

/// Ratio of the largest distance between the first and last pole columns of
/// a clamped NURBS parameter to the control net's diagonal below which the
/// surface closes at a seam in that parameter.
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
